use core::mem::{offset_of, size_of};
use core::ptr::{self, NonNull};
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};

use rikka_nt_executive::Tag;
use rikka_nt_ring0_abi::{SYSTEM_HANDLES, Service, TRACE_HEAD_LEN, TracedEvent};

use super::system::invoke;
use crate::attributes::Attributes;
use crate::attributes::attribute;
use crate::exports::zw;
use crate::level::Spin;
use crate::list;
use crate::status::{INSUFFICIENT_RESOURCES, INVALID_HANDLE, INVALID_PARAMETER, SUCCESS};
use crate::text::letters_until_end;
use crate::thread::{self, Thread};
use crate::{machine, memory, object, process, time};

const TAG: Tag = Tag(u32::from_le_bytes(*b"EtwP"));
const MORE_ENTRIES: u32 = 0x105;
const FOLLOWER_PRIORITY: i8 = 8;

const PACKET_LEN: usize = 0x78;
const WISH_AT: usize = 0x48;
const WISH_LEN: usize = 0x20;
const INDEX_AT: usize = 0x18;

mod control {
    pub(super) const REGISTER: u64 = 0xf;
    pub(super) const RECEIVE_NOTICE: u64 = 0x10;
    pub(super) const TELL_THROUGH_EVENT: u64 = 0x1b;
}

type Name = [u8; 16];
type Enabled = unsafe extern "win64" fn(*const Name, u32, u8, u64, u64, *const u8, *mut u8);

pub(super) struct Provider {
    next: *mut Provider,
    name: Name,
    handle: u64,
    index: u32,
    is_enabled: AtomicBool,
    level: AtomicU8,
    any_of: AtomicU64,
    all_of: AtomicU64,
    routine: Option<Enabled>,
    context: *mut u8,
}

#[derive(Clone, Copy)]
#[repr(C)]
struct Wish {
    is_enabled: u32,
    level: u8,
    reserved: u8,
    session: u16,
    properties: u32,
    more: u32,
    any_of: u64,
    all_of: u64,
}

const _: () = assert!(size_of::<Wish>() == WISH_LEN);

#[repr(C)]
pub(super) struct EventDescriptor {
    id: u16,
    version: u8,
    channel: u8,
    level: u8,
    operation: u8,
    task: u16,
    keyword: u64,
}

#[repr(C)]
struct Head {
    len: u16,
    kind: u16,
    flags: u16,
    property: u16,
    thread: u32,
    process: u32,
    time: u64,
    provider: Name,
    event: [u64; 2],
    spent: u64,
    activity: Name,
}

const _: () = {
    assert!(size_of::<Head>() == TRACE_HEAD_LEN);
    assert!(offset_of!(Head, activity) == 0x40);
};

struct Known {
    first: *mut Provider,
    last_index: u32,
    is_followed: bool,
}

unsafe impl Send for Known {}

static KNOWN: Spin<Known> = Spin::new(Known {
    first: ptr::null_mut(),
    last_index: 0,
    is_followed: false,
});

impl Provider {
    fn wants(&self, level: u8, keyword: u64) -> bool {
        let known_level = self.level.load(Ordering::Relaxed);
        let any_of = self.any_of.load(Ordering::Relaxed);
        let all_of = self.all_of.load(Ordering::Relaxed);
        self.is_enabled.load(Ordering::Acquire)
            && (known_level == 0 || level <= known_level)
            && (keyword == 0
                || (any_of == 0 || keyword & any_of != 0) && keyword & all_of == all_of)
    }

    fn take_wish(&self, wish: &Wish) {
        self.level.store(wish.level, Ordering::Relaxed);
        self.any_of.store(wish.any_of, Ordering::Relaxed);
        self.all_of.store(wish.all_of, Ordering::Relaxed);
        let is_enabled = wish.is_enabled != 0;
        let was_enabled = self.is_enabled.swap(is_enabled, Ordering::AcqRel);
        if let Some(routine) = self.routine.filter(|_| is_enabled || was_enabled) {
            unsafe {
                routine(
                    &raw const self.name,
                    wish.is_enabled,
                    wish.level,
                    wish.any_of,
                    wish.all_of,
                    ptr::null(),
                    self.context,
                );
            }
        }
    }
}

unsafe fn wish_in(packet: &[u8]) -> Wish {
    unsafe {
        packet[WISH_AT..][..WISH_LEN]
            .as_ptr()
            .cast::<Wish>()
            .read_unaligned()
    }
}

unsafe extern "win64" fn follow(event: *mut u8) {
    let event = event as u64;
    loop {
        if invoke(zw!("ZwWaitForSingleObject"), &[event, 0, 0]) != SUCCESS {
            return;
        }
        let mut status = MORE_ENTRIES;
        while status == MORE_ENTRIES {
            let mut packet = [0_u8; PACKET_LEN];
            let mut returned = 0_u32;
            let to = packet.as_mut_ptr() as u64;
            let returned = (&raw mut returned) as u64;
            let given = [
                control::RECEIVE_NOTICE,
                0,
                0,
                to,
                PACKET_LEN as u64,
                returned,
            ];
            status = invoke(zw!("ZwTraceControl"), &given);
            if status != SUCCESS && status != MORE_ENTRIES {
                break;
            }
            let index = packet[INDEX_AT..].first_chunk();
            let index = index.map_or(0, |index| u32::from_le_bytes(*index));
            let wish = unsafe { wish_in(&packet) };
            let provider = find(index);
            if let Some(provider) = unsafe { provider.as_ref() } {
                provider.take_wish(&wish);
            }
        }
    }
}

fn find(index: u32) -> *mut Provider {
    let known = KNOWN.lock();
    let mut at = known.first;
    unsafe {
        while !at.is_null() && (*at).index != index {
            at = (*at).next;
        }
    }
    at
}

fn follow_wishes() {
    const ALL_ACCESS: u64 = 0x1f_0003;
    const RESETS_ITSELF: u64 = 1;
    if core::mem::replace(&mut KNOWN.lock().is_followed, true) {
        return;
    }
    let unnamed = Attributes::named(ptr::null(), attribute::IS_KERNEL_HANDLE);
    let mut event = 0_u64;
    let place = (&raw mut event) as u64;
    let given = [place, ALL_ACCESS, unnamed.address(), RESETS_ITSELF, 0];
    if invoke(zw!("ZwCreateEvent"), &given) != SUCCESS {
        return;
    }
    let own = (event - SYSTEM_HANDLES) as u32;
    let own = (&raw const own) as u64;
    invoke(
        zw!("ZwTraceControl"),
        &[control::TELL_THROUGH_EVENT, own, 4, 0, 0, 0],
    );
    if let Some(made) = thread::create(follow, event as *mut u8, FOLLOWER_PRIORITY) {
        unsafe { object::dereference(made.cast()) };
    }
}

pub(super) unsafe extern "win64" fn register(
    name: *const Name,
    routine: Option<Enabled>,
    context: *mut u8,
    to: *mut *mut Provider,
) -> u32 {
    const HEAD_LEN: usize = 0x28;
    const WANTED_INDEX_AT: usize = 0x14;
    const HANDLE_AT: usize = 0x18;
    if name.is_null() || to.is_null() {
        return INVALID_PARAMETER;
    }
    follow_wishes();
    let index = {
        let mut known = KNOWN.lock();
        known.last_index = known.last_index % u32::from(u16::MAX) + 1;
        known.last_index
    };
    unsafe {
        let name = name.read();
        let mut asked = [0_u8; HEAD_LEN + PACKET_LEN];
        asked[..size_of::<Name>()].copy_from_slice(&name);
        asked[WANTED_INDEX_AT..][..4].copy_from_slice(&index.to_le_bytes());
        let place = asked.as_mut_ptr() as u64;
        let mut returned = 0_u32;
        let given = [
            control::REGISTER,
            place,
            HEAD_LEN as u64,
            place,
            asked.len() as u64,
            (&raw mut returned) as u64,
        ];
        let status = invoke(zw!("ZwTraceControl"), &given);
        if status != SUCCESS {
            return status;
        }
        let handle = asked[HANDLE_AT..].first_chunk();
        let handle = handle.map_or(0, |handle| u64::from_le_bytes(*handle));
        let Some(made) = memory::take(size_of::<Provider>(), TAG) else {
            invoke(zw!("ZwClose"), &[SYSTEM_HANDLES + handle]);
            return INSUFFICIENT_RESOURCES;
        };
        let provider = made.cast::<Provider>().as_ptr();
        provider.write(Provider {
            next: ptr::null_mut(),
            name,
            handle,
            index,
            is_enabled: AtomicBool::new(false),
            level: AtomicU8::new(0),
            any_of: AtomicU64::new(0),
            all_of: AtomicU64::new(0),
            routine,
            context,
        });
        to.write(provider);
        {
            let mut known = KNOWN.lock();
            (*provider).next = known.first;
            known.first = provider;
        }
        (*provider).take_wish(&wish_in(&asked[HEAD_LEN..]));
    }
    SUCCESS
}

unsafe fn forget(provider: *mut Provider) -> bool {
    let mut known = KNOWN.lock();
    unsafe {
        list::unlink(&raw mut known.first, provider, |provider| {
            &raw mut (*provider).next
        })
    }
}

pub(super) unsafe extern "win64" fn unregister(provider: *mut Provider) -> u32 {
    unsafe {
        let Some(place) = NonNull::new(provider).filter(|_| forget(provider)) else {
            return INVALID_HANDLE;
        };
        invoke(zw!("ZwClose"), &[SYSTEM_HANDLES + (*provider).handle]);
        memory::give_back(place.cast());
    }
    SUCCESS
}

pub(super) unsafe extern "win64" fn is_event_wanted(
    provider: *const Provider,
    event: *const EventDescriptor,
) -> u8 {
    unsafe {
        let provider = provider.as_ref();
        provider.is_some_and(|provider| provider.wants((*event).level, (*event).keyword))
    }
    .into()
}

pub(super) unsafe extern "win64" fn is_provider_wanted(
    provider: *const Provider,
    level: u8,
    keyword: u64,
) -> u8 {
    let provider = unsafe { provider.as_ref() };
    provider
        .is_some_and(|provider| provider.wants(level, keyword))
        .into()
}

pub(super) unsafe extern "win64" fn write_transfer(
    provider: *const Provider,
    event: *const EventDescriptor,
    activity: *const Name,
    related: *const Name,
    count: u32,
    pieces: *const u8,
) -> u32 {
    let Some(provider) = (unsafe { provider.as_ref() }) else {
        return INVALID_HANDLE;
    };
    if event.is_null() {
        return INVALID_PARAMETER;
    }
    unsafe {
        if !provider.wants((*event).level, (*event).keyword) {
            return SUCCESS;
        }
        let head = Head {
            len: 0,
            kind: 0,
            flags: 0,
            property: 0,
            thread: 0,
            process: 0,
            time: time::system_time(),
            provider: provider.name,
            event: event.cast::<[u64; 2]>().read_unaligned(),
            spent: 0,
            activity: activity.as_ref().copied().unwrap_or_default(),
        };
        let traced = TracedEvent {
            provider: provider.handle,
            process: process::Process::id(process::current()),
            thread: (*Thread::current()).client.thread,
            head: (&raw const head) as u64,
            related: related as u64,
            pieces: pieces as u64,
            count: count.into(),
        };
        let given = [(&raw const traced) as u64, 0, 0, 0];
        machine::serve(Service::WriteTrace, given)
            .err()
            .unwrap_or(SUCCESS)
    }
}

pub(super) unsafe extern "win64" fn write(
    provider: *const Provider,
    event: *const EventDescriptor,
    activity: *const Name,
    count: u32,
    pieces: *const u8,
) -> u32 {
    unsafe { write_transfer(provider, event, activity, ptr::null(), count, pieces) }
}

pub(super) unsafe extern "win64" fn write_extended(
    provider: *const Provider,
    event: *const EventDescriptor,
    _filter: u64,
    _flags: u32,
    activity: *const Name,
    related: *const Name,
    count: u32,
    pieces: *const u8,
) -> u32 {
    unsafe { write_transfer(provider, event, activity, related, count, pieces) }
}

pub(super) unsafe extern "win64" fn write_string(
    provider: *const Provider,
    level: u8,
    keyword: u64,
    activity: *const Name,
    text: *const u16,
) -> u32 {
    let event = EventDescriptor {
        id: 0,
        version: 0,
        channel: 0,
        level,
        operation: 0,
        task: 0,
        keyword,
    };
    unsafe {
        let len = letters_until_end(text).len() as u64;
        let piece = [text as u64, (len + 1) * 2];
        write(
            provider,
            &raw const event,
            activity,
            1,
            piece.as_ptr().cast(),
        )
    }
}
