use core::mem::transmute;
use core::ptr;

use rikka_nt_executive::Tag;
use rikka_nt_ring0_abi::{InterfaceChange, Service};

use super::{node_of, span};
use crate::driver::UnicodeString;
use crate::io::{self, Device};
use crate::keys::{OpenKey, access};
use crate::level::Spin;
use crate::log;
use crate::status::{
    INSUFFICIENT_RESOURCES, INVALID_DEVICE_REQUEST, OBJECT_NAME_NOT_FOUND, SUCCESS,
};
use crate::text::{BRACED_LEN, Text, braced, letters_of};
use crate::{machine, memory};

const TAG: Tag = Tag(u32::from_le_bytes(*b"PnpD"));
const CLASSES: &str = "\\Registry\\Machine\\System\\CurrentControlSet\\Control\\DeviceClasses\\";
const LOCAL: &str = "\\??\\";
const MOST_WATCHERS: usize = 64;

pub(crate) type Class = [u8; 16];

pub(crate) struct Interface {
    next: *mut Interface,
    class: Class,
    pub(crate) link: Text,
    device: *mut Device,
    is_enabled: bool,
}

struct Known(*mut Interface);

unsafe impl Send for Known {}

static KNOWN: Spin<Known> = Spin::new(Known(ptr::null_mut()));

fn find(is_wanted: impl Fn(&Interface) -> bool) -> *mut Interface {
    let known = KNOWN.lock();
    let mut at = known.0;
    unsafe {
        while !at.is_null() && !is_wanted(&*at) {
            at = (*at).next;
        }
    }
    at
}

pub(crate) unsafe fn find_interface<'a>(link: &[u16]) -> Option<&'a mut Interface> {
    unsafe { find(|interface| interface.link.is(link)).as_mut() }
}

fn link_of(id: &[u16], class: &Class, reference: &[u16]) -> Option<Text> {
    let mark = [b'#' as u16];
    let separator = [b'\\' as u16];
    let mut flat = Text::new(LOCAL.len() + id.len() + 1 + BRACED_LEN + 1 + reference.len())?;
    flat.add_plain(LOCAL);
    for &letter in id {
        let letter = if crate::text::is_separator(letter) {
            mark[0]
        } else {
            letter
        };
        flat.add(&[letter]);
    }
    flat.add(&mark);
    flat.add(&braced(class));
    if !reference.is_empty() {
        flat.add(&separator);
        flat.add(reference);
    }
    Some(flat)
}

pub(crate) fn key_of_interface(link: &[u16], class: &Class) -> Option<Text> {
    let rest = &link[LOCAL.len()..];
    let end = rest
        .iter()
        .position(|&letter| crate::text::is_separator(letter));
    let (whole, reference) = rest.split_at(end.unwrap_or(rest.len()));
    let mut path = Text::new(CLASSES.len() + BRACED_LEN + rest.len() + 8)?;
    path.add_plain(CLASSES);
    path.add(&braced(class));
    path.add_plain("\\##?#");
    path.add(whole);
    path.add_plain("\\#");
    path.add(reference);
    Some(path)
}

impl Interface {
    pub(crate) fn class(&self) -> &Class {
        &self.class
    }

    fn is_of(&self, class: &Class) -> bool {
        self.is_enabled && self.class == *class
    }

    fn enter_registry(&self, id: &[u16]) -> Result<(), u32> {
        let path =
            key_of_interface(self.link.letters(), &self.class).ok_or(INSUFFICIENT_RESOURCES)?;
        let key = OpenKey::create(&path, access::ALL)?;
        key.write_text("SymbolicLink", self.link.letters())?;
        let letters = path.letters();
        let end = letters
            .iter()
            .rposition(|&letter| crate::text::is_separator(letter));
        let above = Text::of(&letters[..end.unwrap_or(0)]).ok_or(INSUFFICIENT_RESOURCES)?;
        OpenKey::open(&above, access::ALL)?.write_text("DeviceInstance", id)
    }
}

pub(crate) unsafe fn register(
    device: *mut Device,
    class: *const Class,
    reference: *const UnicodeString,
) -> Result<Text, u32> {
    unsafe {
        let node = node_of(device).ok_or(INVALID_DEVICE_REQUEST)?;
        let class = class.read();
        let id = node.id.letters();
        let link = link_of(id, &class, letters_of(reference)).ok_or(INSUFFICIENT_RESOURCES)?;
        let told = Text::of(link.letters()).ok_or(INSUFFICIENT_RESOURCES)?;
        if let Some(known) = find_interface(link.letters()) {
            known.device = device;
            return Ok(told);
        }
        let made = memory::take(size_of::<Interface>(), TAG).ok_or(INSUFFICIENT_RESOURCES)?;
        let interface = made.cast::<Interface>().as_ptr();
        interface.write(Interface {
            next: ptr::null_mut(),
            class,
            link,
            device,
            is_enabled: false,
        });
        if let Err(status) = (*interface).enter_registry(id) {
            log!("interface {told} is not in the registry: {status:#x}");
        }
        let mut known = KNOWN.lock();
        (*interface).next = known.0;
        known.0 = interface;
        Ok(told)
    }
}

pub(crate) unsafe fn change_state(link: &[u16], is_enabled: bool) -> Result<(), u32> {
    unsafe {
        let interface = find_interface(link).ok_or(OBJECT_NAME_NOT_FOUND)?;
        if interface.is_enabled == is_enabled {
            return Ok(());
        }
        let node = node_of(interface.device).ok_or(INVALID_DEVICE_REQUEST)?;
        if is_enabled {
            let target = io::name_of(interface.device);
            let status = io::link(interface.link.as_unicode(), &raw const target);
            if io::is_error(status) {
                return Err(status);
            }
        } else {
            io::unlink(interface.link.as_unicode());
        }
        interface.is_enabled = is_enabled;
        let change = InterfaceChange {
            id: span(node.id.letters()),
            link: span(interface.link.letters()),
            class: transmute::<Class, [u64; 2]>(interface.class),
            is_enabled: is_enabled.into(),
        };
        let place = (&raw const change) as u64;
        if let Err(status) = machine::serve(Service::InterfaceChanged, [place, 0, 0, 0]) {
            log!(
                "programs do not hear of interface {}: {status:#x}",
                interface.link
            );
        }
        tell(interface, is_enabled);
    }
    Ok(())
}

pub(super) unsafe fn end_all_of(device: *mut Device) {
    loop {
        let is_left =
            |interface: &Interface| interface.is_enabled && ptr::eq(interface.device, device);
        let Some(interface) = (unsafe { find(is_left).as_ref() }) else {
            return;
        };
        if unsafe { change_state(interface.link.letters(), false) }.is_err() {
            return;
        }
    }
}

fn first_of_class(from: *mut Interface, class: &Class) -> *mut Interface {
    let mut at = from;
    while let Some(interface) = unsafe { at.as_ref() }
        && !interface.is_of(class)
    {
        at = interface.next;
    }
    at
}

pub(crate) fn enabled_in(
    class: &Class,
    device: *mut Device,
    takes_all: bool,
    mut each: impl FnMut(&[u16]),
) {
    let known = KNOWN.lock();
    let mut at = known.0;
    while let Some(interface) = unsafe { at.as_ref() } {
        let is_wanted = interface.is_of(class) || takes_all && interface.class == *class;
        if is_wanted && (device.is_null() || ptr::eq(interface.device, device)) {
            each(interface.link.letters());
        }
        at = interface.next;
    }
}

mod category {
    pub(super) const INTERFACE: u32 = 2;
    pub(super) const TARGET: u32 = 3;
}

const ARRIVED: Class = [
    0x04, 0x40, 0x3a, 0xcb, 0xf0, 0x46, 0xd0, 0x11, 0xb0, 0x8f, 0x00, 0x60, 0x97, 0x13, 0x05, 0x3f,
];
const LEFT: Class = [
    0x05, 0x40, 0x3a, 0xcb, 0xf0, 0x46, 0xd0, 0x11, 0xb0, 0x8f, 0x00, 0x60, 0x97, 0x13, 0x05, 0x3f,
];

#[repr(C)]
struct InterfaceNotice {
    version: u16,
    len: u16,
    event: Class,
    class: Class,
    link: *const UnicodeString,
}

#[derive(Clone, Copy)]
pub(crate) struct Wish {
    pub(crate) category: u32,
    pub(crate) class: Class,
    pub(crate) device: u64,
    pub(crate) routine: u64,
    pub(crate) context: u64,
}

struct Watchers {
    known: [Option<(u64, Wish)>; MOST_WATCHERS],
    last: u64,
}

static WATCHERS: Spin<Watchers> = Spin::new(Watchers {
    known: [None; MOST_WATCHERS],
    last: 0,
});

type Routine = unsafe extern "win64" fn(*const u8, u64) -> u32;

unsafe fn tell_one(wish: &Wish, link: &Text, event: Class) {
    let notice = InterfaceNotice {
        version: 1,
        len: size_of::<InterfaceNotice>() as u16,
        event,
        class: wish.class,
        link: link.as_unicode(),
    };
    unsafe {
        let routine: Routine = transmute(wish.routine);
        routine((&raw const notice).cast(), wish.context);
    }
}

unsafe fn tell(interface: &Interface, is_arrival: bool) {
    let watchers = WATCHERS.lock().known;
    let is_wanted =
        |wish: &&Wish| wish.category == category::INTERFACE && wish.class == interface.class;
    let watchers = watchers.iter().flatten().map(|(_, wish)| wish);
    for wish in watchers.filter(is_wanted) {
        let event = if is_arrival { ARRIVED } else { LEFT };
        unsafe { tell_one(wish, &interface.link, event) };
    }
}

pub(crate) unsafe fn tell_target(device: *mut Device, notice: *const u8) {
    let watchers = WATCHERS.lock().known;
    let watchers = watchers.iter().flatten().map(|(_, wish)| wish);
    let is_wanted = |wish: &&Wish| {
        let watched = wish.device as *mut Device;
        let is_same = || unsafe { ptr::eq(io::highest(watched), io::highest(device)) };
        wish.category == category::TARGET && is_same()
    };
    for wish in watchers.filter(is_wanted) {
        unsafe {
            let routine: Routine = transmute(wish.routine);
            routine(notice, wish.context);
        }
    }
}

pub(crate) unsafe fn watch(wish: Wish, tells_of_existing: bool) -> Result<u64, u32> {
    let cookie = {
        let mut watchers = WATCHERS.lock();
        watchers.last += 1;
        let cookie = watchers.last;
        let mut known = watchers.known.iter_mut();
        *known
            .find(|known| known.is_none())
            .ok_or(INSUFFICIENT_RESOURCES)? = Some((cookie, wish));
        cookie
    };
    if tells_of_existing && wish.category == category::INTERFACE {
        let mut at = first_of_class(KNOWN.lock().0, &wish.class);
        while let Some(interface) = unsafe { at.as_ref() } {
            unsafe { tell_one(&wish, &interface.link, ARRIVED) };
            let _known = KNOWN.lock();
            at = first_of_class(interface.next, &wish.class);
        }
    }
    Ok(cookie)
}

pub(crate) fn unwatch(cookie: u64) -> u32 {
    let mut watchers = WATCHERS.lock();
    let is_it = |known: &&mut Option<(u64, Wish)>| known.is_some_and(|(known, _)| known == cookie);
    if let Some(known) = watchers.known.iter_mut().find(is_it) {
        *known = None;
    }
    SUCCESS
}
