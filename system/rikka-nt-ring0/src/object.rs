use core::cell::UnsafeCell;
use core::mem::{offset_of, size_of};
use core::ops::RangeInclusive;
use core::ptr::{self, NonNull};
use core::sync::atomic::{AtomicI64, AtomicPtr, AtomicU32, Ordering};

use rikka_nt_executive::Tag;
use rikka_nt_ring0_abi::SYSTEM_HANDLES;

use crate::driver::UnicodeString;
use crate::level::Spin;
use crate::list::ListEntry;
use crate::panic::stop;
use crate::status::INVALID_HANDLE;
use crate::{exports, foreign, io, memory, process};

const TAG: Tag = Tag(u32::from_le_bytes(*b"ObjT"));
const KERNEL_HANDLES: u64 = 0xffff_ffff_8000_0000;
const HANDLE_STEP: u64 = 4;
const FIRST_ROOM: usize = 256;
const IS_KERNEL_OBJECT: u8 = 2;
const MOST_TYPES: usize = 64;
const FIRST_NEW_TYPE: usize = 48;

const REFERENCE_BY_POINTER: u64 = 0x18;

pub(crate) const TYPE_MISMATCH: u32 = 0xc000_0024;
pub(crate) const HANDLE_NOT_CLOSABLE: u32 = 0xc000_0235;

type CloseProcedure = unsafe extern "win64" fn(*mut u8, *mut u8, u64, u64);
type DeleteProcedure = unsafe extern "win64" fn(*mut u8);
type OkayToCloseProcedure = unsafe extern "win64" fn(*mut u8, *mut u8, u64, i8) -> u8;

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(crate) struct TypeInfo {
    len: u16,
    flags: u16,
    code: u32,
    invalid_attributes: u32,
    mapping: [u32; 4],
    valid_access: u32,
    retained_access: u32,
    pool: u32,
    paged_charge: u32,
    pool_charge: u32,
    dump: u64,
    open: u64,
    close: Option<CloseProcedure>,
    delete: Option<DeleteProcedure>,
    parse: u64,
    security: u64,
    query_name: u64,
    is_okay_to_close: Option<OkayToCloseProcedure>,
    wait: [u32; 2],
}

#[derive(Debug)]
#[repr(C)]
pub(crate) struct RawType {
    line: ListEntry,
    name: UnicodeString,
    default: u64,
    index: u8,
    objects: AtomicU32,
    handles: AtomicU32,
    most: [u32; 2],
    pub(crate) info: TypeInfo,
    lock: u64,
    key: u32,
    callbacks: ListEntry,
    masks: [u32; 2],
    forget: Option<unsafe fn(NonNull<u8>)>,
}

const _: () = {
    assert!(size_of::<TypeInfo>() == 0x78);
    assert!(offset_of!(TypeInfo, close) == 0x40);
    assert!(offset_of!(RawType, index) == 0x28);
    assert!(offset_of!(RawType, info) == 0x40);
    assert!(offset_of!(RawType, callbacks) == 0xc8);
    assert!(offset_of!(RawType, forget) == 0xe0);
};

#[derive(Debug)]
#[repr(transparent)]
pub(crate) struct Type(UnsafeCell<RawType>);

unsafe impl Sync for Type {}

const SUPPORTS_CALLBACKS: u16 = 1 << 6;
const ALL_ACCESS: u32 = 0x001f_ffff;
const ALL_RIGHTS: [u32; 4] = [0x0002_0000, 0x0002_0000, 0x0012_0000, ALL_ACCESS];

impl Type {
    const fn new(
        index: u8,
        name: &'static [u16],
        flags: u16,
        forget: Option<unsafe fn(NonNull<u8>)>,
    ) -> Self {
        let len = (name.len() * 2) as u16;
        Self(UnsafeCell::new(RawType {
            line: ListEntry::NONE,
            name: UnicodeString {
                len,
                room: len,
                letters: name.as_ptr().cast_mut(),
            },
            default: 0,
            index,
            objects: AtomicU32::new(0),
            handles: AtomicU32::new(0),
            most: [0; 2],
            info: TypeInfo {
                len: size_of::<TypeInfo>() as u16,
                flags,
                code: 0,
                invalid_attributes: 0,
                mapping: ALL_RIGHTS,
                valid_access: ALL_ACCESS,
                retained_access: 0,
                pool: 0,
                paged_charge: 0,
                pool_charge: 0,
                dump: 0,
                open: 0,
                close: None,
                delete: None,
                parse: 0,
                security: 0,
                query_name: 0,
                is_okay_to_close: None,
                wait: [0; 2],
            },
            lock: 0,
            key: 0,
            callbacks: ListEntry::NONE,
            masks: [0; 2],
            forget,
        }))
    }

    pub(crate) fn raw(&self) -> *mut RawType {
        self.0.get()
    }
}

const fn widen<const LEN: usize>(name: &str) -> [u16; LEN] {
    let bytes = name.as_bytes();
    let mut letters = [0; LEN];
    let mut at = 0;
    while at < LEN {
        letters[at] = bytes[at] as u16;
        at += 1;
    }
    letters
}

macro_rules! types {
    ($($known:ident = $index:literal, $name:literal, $flags:expr, $forget:expr;)*) => {
        $(pub(crate) static $known: Type = {
            static NAME: [u16; $name.len()] = widen($name);
            Type::new($index, &NAME, $flags, $forget)
        };)*

        static KNOWN_TYPES: &[&Type] = &[$(&$known),*];
    };
}

types! {
    TOKEN = 5, "Token", 0, Some(foreign::forget);
    JOB = 6, "Job", 0, Some(foreign::forget);
    PROCESS = 7, "Process", SUPPORTS_CALLBACKS, Some(process::delete);
    THREAD = 8, "Thread", SUPPORTS_CALLBACKS, Some(process::delete_thread);
    EVENT = 16, "Event", 0, Some(foreign::forget);
    MUTANT = 17, "Mutant", 0, Some(foreign::forget);
    CALLBACK = 18, "Callback", 0, Some(exports::forget_callback);
    SEMAPHORE = 19, "Semaphore", 0, Some(foreign::forget);
    TIMER = 20, "Timer", 0, Some(foreign::forget);
    DEVICE = 31, "Device", 0, Some(io::forget_device);
    DRIVER = 32, "Driver", 0, None;
    COMPLETION = 36, "IoCompletion", 0, Some(foreign::forget);
    FILE = 37, "File", 0, Some(io::forget_file);
    SECTION = 42, "Section", 0, Some(foreign::forget);
    WINDOW_STATION = 24, "WindowStation", 0, None;
    DESKTOP = 25, "Desktop", 0, None;
    COMPOSITION = 26, "Composition", 0, None;
    RAW_INPUT = 27, "RawInputManager", 0, None;
    CORE_MESSAGING = 28, "CoreMessaging", 0, None;
    ACTIVATION = 29, "ActivationObject", 0, None;
    ADAPTER = 33, "Adapter", 0, None;
    TRANSACTION = 39, "TmTx", 0, None;
    PARTITION = 9, "Partition", 0, None;
    KEY = 44, "Key", 0, Some(foreign::forget);
    OTHER = 47, "Other", 0, Some(foreign::forget);
}

static TYPES: [AtomicPtr<Type>; MOST_TYPES] =
    [const { AtomicPtr::new(ptr::null_mut()) }; MOST_TYPES];

pub(crate) fn begin() {
    for &kind in KNOWN_TYPES {
        unsafe { enter(kind, (*kind.raw()).index) };
    }
}

unsafe fn enter(kind: *const Type, index: u8) {
    unsafe {
        let raw = (*kind).raw();
        (*raw).index = index;
        ListEntry::begin(&raw mut (*raw).line);
        ListEntry::begin(&raw mut (*raw).callbacks);
        TYPES[usize::from(index)].store(kind.cast_mut(), Ordering::Release);
    }
}

pub(crate) unsafe fn create_type(name: &UnicodeString, info: &TypeInfo) -> Option<NonNull<Type>> {
    let index = (FIRST_NEW_TYPE..MOST_TYPES)
        .find(|&index| TYPES[index].load(Ordering::Acquire).is_null())?;
    let len = usize::from(name.len);
    let made = memory::take(size_of::<Type>() + len, TAG)?;
    unsafe {
        let letters = made.add(size_of::<Type>());
        ptr::copy_nonoverlapping(name.letters.cast(), letters.as_ptr(), len);
        let made = made.cast::<Type>();
        made.write(Type::new(index as u8, &[], 0, None));
        let raw = made.as_ref().raw();
        (*raw).name = UnicodeString {
            len: name.len,
            room: name.len,
            letters: letters.cast().as_ptr(),
        };
        (*raw).info = *info;
        enter(made.as_ptr(), index as u8);
        Some(made)
    }
}

#[repr(C)]
struct Header {
    pointers: AtomicI64,
    handles: AtomicI64,
    lock: u64,
    kind: u8,
    trace: u8,
    has: u8,
    flags: u8,
    reserved: u32,
    creation: u64,
    security: u64,
}

const _: () = assert!(size_of::<Header>() == 0x30);

fn header_of(object: NonNull<u8>) -> *mut Header {
    unsafe { object.as_ptr().sub(size_of::<Header>()).cast() }
}

pub(crate) unsafe fn type_of(object: NonNull<u8>) -> *const Type {
    let index = unsafe { (*header_of(object)).kind };
    TYPES[usize::from(index) % MOST_TYPES].load(Ordering::Acquire)
}

pub(crate) unsafe fn is(object: NonNull<u8>, kind: &Type) -> bool {
    ptr::eq(unsafe { type_of(object) }, kind)
}

pub(crate) unsafe fn wanted_name(object: NonNull<u8>) -> *mut u64 {
    unsafe { &raw mut (*header_of(object)).creation }
}

pub(crate) unsafe fn security(object: NonNull<u8>) -> *mut u64 {
    unsafe { &raw mut (*header_of(object)).security }
}

pub(crate) fn create(kind: &Type, len: usize) -> Option<NonNull<u8>> {
    let whole = size_of::<Header>() + len;
    let block = memory::take(whole, TAG)?;
    unsafe {
        let raw = kind.raw();
        (*raw).objects.fetch_add(1, Ordering::Relaxed);
        block.write_bytes(0, whole);
        block.cast::<Header>().write(Header {
            pointers: AtomicI64::new(1),
            handles: AtomicI64::new(0),
            lock: 0,
            kind: (*raw).index,
            trace: 0,
            has: 0,
            flags: IS_KERNEL_OBJECT,
            reserved: 0,
            creation: 0,
            security: 0,
        });
        Some(block.add(size_of::<Header>()))
    }
}

pub(crate) unsafe fn reference(object: NonNull<u8>) -> i64 {
    unsafe {
        (*header_of(object))
            .pointers
            .fetch_add(1, Ordering::Relaxed)
            + 1
    }
}

pub(crate) unsafe fn reference_if_kept(object: NonNull<u8>) -> bool {
    let more = |count: i64| (count > 0).then_some(count + 1);
    let pointers = unsafe { &(*header_of(object)).pointers };
    let kept = pointers.try_update(Ordering::Relaxed, Ordering::Relaxed, more);
    kept.is_ok()
}

pub(crate) unsafe fn dereference(object: NonNull<u8>) -> i64 {
    let header = header_of(object);
    unsafe {
        let left = (*header).pointers.fetch_sub(1, Ordering::AcqRel) - 1;
        if left < 0 {
            stop(REFERENCE_BY_POINTER, [0, object.as_ptr() as u64, 0, 0]);
        }
        if left == 0 {
            let raw = (*type_of(object)).raw();
            if let Some(forget) = (*raw).forget {
                forget(object);
            }
            if let Some(security) = NonNull::new((*header).security as *mut u8) {
                memory::give_back(security);
            }
            if let Some(delete) = (*raw).info.delete {
                delete(object.as_ptr());
            }
            (*raw).objects.fetch_sub(1, Ordering::Relaxed);
            memory::give_back(NonNull::new_unchecked(header.cast()));
        }
        left
    }
}

#[derive(Clone, Copy)]
struct Opened {
    object: NonNull<u8>,
    access: u32,
}

struct Named {
    next: *mut Named,
    object: NonNull<u8>,
    name: UnicodeString,
}

struct Names(*mut Named);

unsafe impl Send for Names {}

static NAMES: Spin<Names> = Spin::new(Names(ptr::null_mut()));

pub(crate) unsafe fn enter_name(object: NonNull<u8>, name: &UnicodeString) -> bool {
    let len = usize::from(name.len);
    let head = size_of::<Named>();
    let Some(made) = memory::take(head + len, TAG) else {
        return false;
    };
    let mut names = NAMES.lock();
    unsafe {
        let letters = made.add(head).cast::<u16>().as_ptr();
        ptr::copy_nonoverlapping(name.letters, letters, len / 2);
        let made = made.cast::<Named>().as_ptr();
        made.write(Named {
            next: names.0,
            object,
            name: UnicodeString {
                len: name.len,
                room: name.len,
                letters,
            },
        });
        names.0 = made;
    }
    true
}

unsafe fn forget_names(object: NonNull<u8>) {
    let mut names = NAMES.lock();
    let mut place = &raw mut names.0;
    unsafe {
        while !(*place).is_null() {
            let named = *place;
            if (*named).object == object {
                place.write((*named).next);
                memory::give_back(NonNull::new_unchecked(named.cast()));
            } else {
                place = &raw mut (*named).next;
            }
        }
    }
}

pub(crate) fn find_name(is_it: impl Fn(&UnicodeString) -> bool) -> Option<NonNull<u8>> {
    let names = NAMES.lock();
    let mut at = names.0;
    unsafe {
        while !at.is_null() {
            if is_it(&(*at).name) {
                reference((*at).object);
                return Some((*at).object);
            }
            at = (*at).next;
        }
    }
    None
}

struct Handles {
    places: *mut Option<Opened>,
    room: usize,
    next: usize,
}

unsafe impl Send for Handles {}

static HANDLES: Spin<Handles> = Spin::new(Handles {
    places: ptr::null_mut(),
    room: 0,
    next: 0,
});

impl Handles {
    fn grow(&mut self) -> Option<()> {
        let room = (self.room * 2).max(FIRST_ROOM);
        let len = room * size_of::<Option<Opened>>();
        let places = memory::take(len, TAG)?.cast::<Option<Opened>>();
        unsafe {
            places.cast::<u8>().write_bytes(0, len);
            if let Some(old) = NonNull::new(self.places) {
                places.copy_from_nonoverlapping(old, self.room);
                memory::give_back(old.cast());
            }
        }
        self.places = places.as_ptr();
        self.room = room;
        Some(())
    }

    fn place(&self, handle: u64) -> Option<*mut Option<Opened>> {
        let index = handle.checked_sub(KERNEL_HANDLES)? / HANDLE_STEP;
        let index = usize::try_from(index).ok()?.checked_sub(1)?;
        (index < self.room).then(|| unsafe { self.places.add(index) })
    }

    fn insert(&mut self, opened: Opened) -> Option<u64> {
        let find = |handles: &Self| {
            let order = (handles.next..handles.room).chain(0..handles.next);
            order
                .into_iter()
                .find(|&index| unsafe { (*handles.places.add(index)).is_none() })
        };
        let index = match find(self) {
            Some(index) => index,
            None => {
                self.grow()?;
                find(self)?
            }
        };
        unsafe { self.places.add(index).write(Some(opened)) };
        self.next = index + 1;
        Some(KERNEL_HANDLES + (index as u64 + 1) * HANDLE_STEP)
    }
}

pub(crate) unsafe fn open(object: NonNull<u8>, access: u32) -> Option<u64> {
    let mut handles = HANDLES.lock();
    let handle = handles.insert(Opened { object, access })?;
    unsafe {
        reference(object);
        (*header_of(object)).handles.fetch_add(1, Ordering::Relaxed);
        let raw = (*type_of(object)).raw();
        (*raw).handles.fetch_add(1, Ordering::Relaxed);
    }
    Some(handle)
}

pub(crate) fn is_own(handle: u64) -> bool {
    (KERNEL_HANDLES..SYSTEM_HANDLES).contains(&handle)
}

pub(crate) fn close(handle: u64) -> Result<(), u32> {
    const KERNEL_MODE: i8 = 0;
    const PSEUDO: RangeInclusive<i64> = -6..=-1;
    if PSEUDO.contains(&handle.cast_signed()) {
        return Ok(());
    }
    let look = || {
        let handles = HANDLES.lock();
        let place = handles.place(handle)?;
        unsafe { *place }
    };
    let Opened { object, .. } = look().ok_or(INVALID_HANDLE)?;
    let process = process::current().cast();
    unsafe {
        let info = &raw const (*(*type_of(object)).raw()).info;
        if let Some(is_okay) = (*info).is_okay_to_close
            && is_okay(process, object.as_ptr(), handle, KERNEL_MODE) == 0
        {
            return Err(HANDLE_NOT_CLOSABLE);
        }
        {
            let handles = HANDLES.lock();
            let place = handles.place(handle).ok_or(INVALID_HANDLE)?;
            (*place).take().ok_or(INVALID_HANDLE)?;
        }
        let before = (*header_of(object)).handles.fetch_sub(1, Ordering::AcqRel) as u64;
        (*(*type_of(object)).raw())
            .handles
            .fetch_sub(1, Ordering::Relaxed);
        if before == 1 {
            forget_names(object);
        }
        if let Some(close) = (*info).close {
            close(process, object.as_ptr(), before, before);
        }
        dereference(object);
    }
    Ok(())
}

pub(crate) fn find(handle: u64, kind: *const Type) -> Result<(NonNull<u8>, u32), u32> {
    let handles = HANDLES.lock();
    let place = handles.place(handle).ok_or(INVALID_HANDLE)?;
    let Opened { object, access } = unsafe { *place }.ok_or(INVALID_HANDLE)?;
    if !kind.is_null() && !ptr::eq(unsafe { type_of(object) }, kind) {
        return Err(TYPE_MISMATCH);
    }
    unsafe { reference(object) };
    Ok((object, access))
}
