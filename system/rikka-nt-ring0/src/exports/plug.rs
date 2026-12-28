use core::ptr;
use core::slice;

use super::executive::{self, WorkItem};
use super::pool;
use crate::driver::{Driver, UnicodeString};
use crate::io::{self, Device, FileObject};
use crate::keys::{OpenKey, Value, access, kind};
use crate::object;
use crate::plug::{self, Interface, Wish};
use crate::status::{
    BUFFER_TOO_SMALL, INSUFFICIENT_RESOURCES, INVALID_DEVICE_REQUEST, INVALID_PARAMETER, NOT_FOUND,
    OBJECT_NAME_NOT_FOUND, PENDING, SUCCESS,
};
use crate::text::{Text, braced, letters_of};

const CLASSES: &str = "\\Registry\\Machine\\System\\CurrentControlSet\\Control\\Class\\";

fn status_of(done: Result<(), u32>) -> u32 {
    done.err().unwrap_or(SUCCESS)
}

unsafe fn id_of<'a>(device: *mut Device) -> Result<&'a [u16], u32> {
    let node = unsafe { plug::node_of(device) }.ok_or(INVALID_DEVICE_REQUEST)?;
    Ok(node.id.letters())
}

unsafe fn give(bytes: &[u8], to: *mut u8, room: u32, needed: *mut u32) -> u32 {
    unsafe {
        if let Some(needed) = needed.as_mut() {
            *needed = bytes.len() as u32;
        }
        if (room as usize) < bytes.len() {
            return BUFFER_TOO_SMALL;
        }
        ptr::copy_nonoverlapping(bytes.as_ptr(), to, bytes.len());
    }
    SUCCESS
}

fn bytes_of(letters: &[u16]) -> &[u8] {
    unsafe { slice::from_raw_parts(letters.as_ptr().cast(), size_of_val(letters)) }
}

unsafe fn give_text(text: &[u16], to: *mut u8, room: u32, needed: *mut u32) -> u32 {
    match Text::of(text) {
        Some(text) => unsafe {
            let first = text.letters().as_ptr();
            let whole = slice::from_raw_parts(first, text.letters().len() + 1);
            give(bytes_of(whole), to, room, needed)
        },
        None => INSUFFICIENT_RESOURCES,
    }
}

mod property {
    pub(super) const OBJECT_NAME: u32 = 11;
    pub(super) const BUS_CLASS: u32 = 12;
    pub(super) const LEGACY_BUS: u32 = 13;
    pub(super) const BUS_NUMBER: u32 = 14;
    pub(super) const ENUMERATOR: u32 = 15;
    pub(super) const INSTALL_STATE: u32 = 18;
    pub(super) const REMOVAL_POLICY: u32 = 19;
    pub(super) const FLAG: u32 = 0xffff;
}

fn value_name(property: u32) -> Option<&'static str> {
    const NAMES: [(u32, &str); 13] = [
        (0, "DeviceDesc"),
        (1, "HardwareID"),
        (2, "CompatibleIDs"),
        (5, "Class"),
        (6, "ClassGUID"),
        (7, "Driver"),
        (8, "Mfg"),
        (9, "FriendlyName"),
        (10, "LocationInformation"),
        (16, "Address"),
        (17, "UINumber"),
        (0x16, "ContainerID"),
        (4, "Service"),
    ];
    let found = NAMES.iter().find(|(known, _)| *known == property);
    found.map(|(_, name)| *name)
}

pub(super) unsafe extern "win64" fn property(
    device: *mut Device,
    property: u32,
    room: u32,
    to: *mut u8,
    needed: *mut u32,
) -> u32 {
    const ROOT_BUS: [u8; 16] = [
        0xeb, 0x20, 0x5b, 0xe9, 0x5c, 0x5e, 0xd0, 0x4c, 0x97, 0x55, 0x9e, 0x37, 0x65, 0x99, 0x4f,
        0x4d,
    ];
    const INTERNAL_BUS: i32 = 0;
    const EXPECTS_NO_REMOVAL: u32 = 1;
    let property = property & property::FLAG;
    unsafe {
        let id = match id_of(device) {
            Ok(id) => id,
            Err(status) => return status,
        };
        match property {
            property::OBJECT_NAME => {
                let name = io::name_of(device);
                give_text(letters_of(&raw const name), to, room, needed)
            }
            property::BUS_CLASS => give(&ROOT_BUS, to, room, needed),
            property::LEGACY_BUS => give(&INTERNAL_BUS.to_le_bytes(), to, room, needed),
            property::BUS_NUMBER | property::INSTALL_STATE => {
                give(&0_u32.to_le_bytes(), to, room, needed)
            }
            property::REMOVAL_POLICY => give(&EXPECTS_NO_REMOVAL.to_le_bytes(), to, room, needed),
            property::ENUMERATOR => give_text(plug::enumerator(id), to, room, needed),
            property => {
                let Some(name) = value_name(property) else {
                    return OBJECT_NAME_NOT_FOUND;
                };
                let key = plug::key_of(id, access::READS);
                match key.and_then(|key| key.read(name)) {
                    Ok(value) => give(value.bytes(), to, room, needed),
                    Err(status) => status,
                }
            }
        }
    }
}

#[repr(C)]
pub(super) struct PropertyKey {
    class: [u8; 16],
    number: u32,
}

const DEVICE_PROPERTY: u32 = 0xffff_0000;

unsafe fn property_path(base: &Text, key: *const PropertyKey) -> Option<Text> {
    let letters = base.letters();
    let mut path = Text::new(letters.len() + 64)?;
    unsafe {
        path.add(letters);
        path.add_plain("\\Properties\\");
        path.add(&braced(&(*key).class));
        path.add_plain("\\");
        path.add(&crate::text::hexadecimal::<4>((*key).number.into()));
    }
    Some(path)
}

unsafe fn read_property(
    base: Option<Text>,
    key: *const PropertyKey,
    room: u32,
    to: *mut u8,
    needed: *mut u32,
    property_kind: *mut u32,
) -> u32 {
    let read = |path: Text| -> Result<Value, u32> { OpenKey::open(&path, access::READS)?.read("") };
    unsafe {
        let Some(path) = base.and_then(|base| property_path(&base, key)) else {
            return INSUFFICIENT_RESOURCES;
        };
        let Ok(value) = read(path) else {
            return NOT_FOUND;
        };
        if let Some(property_kind) = property_kind.as_mut() {
            *property_kind = value.kind & !DEVICE_PROPERTY;
        }
        give(value.bytes(), to, room, needed)
    }
}

unsafe fn write_property(
    base: Option<Text>,
    key: *const PropertyKey,
    property_kind: u32,
    bytes: *const u8,
    len: u32,
) -> u32 {
    unsafe {
        let Some(path) = base.and_then(|base| property_path(&base, key)) else {
            return INSUFFICIENT_RESOURCES;
        };
        let bytes = if bytes.is_null() {
            &[]
        } else {
            slice::from_raw_parts(bytes, len as usize)
        };
        let made = OpenKey::create(&path, access::ALL);
        status_of(made.and_then(|key| key.write("", DEVICE_PROPERTY | property_kind, bytes)))
    }
}

pub(super) unsafe extern "win64" fn property_data(
    device: *mut Device,
    key: *const PropertyKey,
    _language: u32,
    _flags: u32,
    room: u32,
    to: *mut u8,
    needed: *mut u32,
    property_kind: *mut u32,
) -> u32 {
    unsafe {
        match id_of(device) {
            Ok(id) => read_property(plug::path_of(id), key, room, to, needed, property_kind),
            Err(status) => status,
        }
    }
}

pub(super) unsafe extern "win64" fn set_property_data(
    device: *mut Device,
    key: *const PropertyKey,
    _language: u32,
    _flags: u32,
    property_kind: u32,
    len: u32,
    bytes: *const u8,
) -> u32 {
    unsafe {
        match id_of(device) {
            Ok(id) => write_property(plug::path_of(id), key, property_kind, bytes, len),
            Err(status) => status,
        }
    }
}

unsafe fn base_of_interface(link: *const UnicodeString) -> Result<Option<Text>, u32> {
    unsafe {
        let link = letters_of(link);
        let interface: &Interface = plug::find_interface(link).ok_or(OBJECT_NAME_NOT_FOUND)?;
        Ok(plug::key_of_interface(link, interface.class()))
    }
}

pub(super) unsafe extern "win64" fn interface_property_data(
    link: *const UnicodeString,
    key: *const PropertyKey,
    _language: u32,
    _flags: u32,
    room: u32,
    to: *mut u8,
    needed: *mut u32,
    property_kind: *mut u32,
) -> u32 {
    unsafe {
        match base_of_interface(link) {
            Ok(base) => read_property(base, key, room, to, needed, property_kind),
            Err(status) => status,
        }
    }
}

pub(super) unsafe extern "win64" fn set_interface_property_data(
    link: *const UnicodeString,
    key: *const PropertyKey,
    _language: u32,
    _flags: u32,
    property_kind: u32,
    len: u32,
    bytes: *const u8,
) -> u32 {
    unsafe {
        match base_of_interface(link) {
            Ok(base) => write_property(base, key, property_kind, bytes, len),
            Err(status) => status,
        }
    }
}

pub(super) unsafe extern "win64" fn open_key(
    device: *mut Device,
    which: u32,
    access: u32,
    to: *mut u64,
) -> u32 {
    const OF_DEVICE: u32 = 1;
    const OF_DRIVER: u32 = 2;
    let open = |id: &[u16]| -> Result<OpenKey, u32> {
        let path = if which & OF_DEVICE != 0 {
            let mut path = plug::path_of(id).ok_or(INSUFFICIENT_RESOURCES)?;
            let mut below = Text::new(path.letters().len() + 32).ok_or(INSUFFICIENT_RESOURCES)?;
            below.add(path.letters());
            below.add_plain("\\Device Parameters");
            core::mem::swap(&mut path, &mut below);
            path
        } else if which & OF_DRIVER != 0 {
            let driver = plug::key_of(id, access::READS)?.read("Driver")?;
            let mut path =
                Text::new(CLASSES.len() + driver.text().len()).ok_or(INSUFFICIENT_RESOURCES)?;
            path.add_plain(CLASSES);
            path.add(driver.text());
            path
        } else {
            return Err(INVALID_PARAMETER);
        };
        OpenKey::create(&path, access)
    };
    unsafe {
        match id_of(device).and_then(open) {
            Ok(key) => {
                to.write(key.into_handle());
                SUCCESS
            }
            Err(status) => status,
        }
    }
}

pub(super) unsafe extern "win64" fn register_interface(
    device: *mut Device,
    class: *const [u8; 16],
    reference: *const UnicodeString,
    to: *mut UnicodeString,
) -> u32 {
    unsafe {
        match plug::register(device, class, reference) {
            Ok(link) => {
                to.write(link.into_raw());
                SUCCESS
            }
            Err(status) => status,
        }
    }
}

pub(super) unsafe extern "win64" fn set_interface_state(
    link: *const UnicodeString,
    is_enabled: u8,
) -> u32 {
    unsafe { status_of(plug::change_state(letters_of(link), is_enabled != 0)) }
}

pub(super) unsafe extern "win64" fn interfaces(
    class: *const [u8; 16],
    device: *mut Device,
    flags: u32,
    to: *mut *mut u16,
) -> u32 {
    const TAKES_ALL: u32 = 1;
    let takes_all = flags & TAKES_ALL != 0;
    unsafe {
        let class = class.read();
        let mut count = 1;
        plug::enabled_in(&class, device, takes_all, |link| count += link.len() + 1);
        let tag = u32::from_le_bytes(*b"PnpL");
        let letters = pool::allocate(0, count * size_of::<u16>(), tag).cast::<u16>();
        if letters.is_null() {
            return INSUFFICIENT_RESOURCES;
        }
        let mut at = 0;
        plug::enabled_in(&class, device, takes_all, |link| {
            if at + link.len() + 1 < count {
                ptr::copy_nonoverlapping(link.as_ptr(), letters.add(at), link.len());
                letters.add(at + link.len()).write(0);
                at += link.len() + 1;
            }
        });
        letters.add(at).write(0);
        to.write(letters);
    }
    SUCCESS
}

pub(super) unsafe extern "win64" fn open_interface_key(
    link: *const UnicodeString,
    access: u32,
    to: *mut u64,
) -> u32 {
    unsafe {
        let base = match base_of_interface(link) {
            Ok(Some(base)) => base,
            Ok(None) => return INSUFFICIENT_RESOURCES,
            Err(status) => return status,
        };
        let Some(mut path) = Text::new(base.letters().len() + 32) else {
            return INSUFFICIENT_RESOURCES;
        };
        path.add(base.letters());
        path.add_plain("\\Device Parameters");
        match OpenKey::create(&path, access) {
            Ok(key) => {
                to.write(key.into_handle());
                SUCCESS
            }
            Err(status) => status,
        }
    }
}

pub(super) unsafe extern "win64" fn watch(
    category: u32,
    flags: u32,
    subject: *const u8,
    _driver: *mut Driver,
    routine: u64,
    context: u64,
    to: *mut u64,
) -> u32 {
    const INTERFACES: u32 = 2;
    const TARGET: u32 = 3;
    const TELLS_OF_EXISTING: u32 = 1;
    unsafe {
        let class = if category == INTERFACES {
            subject.cast::<[u8; 16]>().read_unaligned()
        } else {
            [0; 16]
        };
        let device = if category == TARGET {
            (*subject.cast::<FileObject>()).device as u64
        } else {
            0
        };
        let wish = Wish {
            category,
            class,
            device,
            routine,
            context,
        };
        match plug::watch(wish, flags & TELLS_OF_EXISTING != 0) {
            Ok(cookie) => {
                to.write(cookie);
                SUCCESS
            }
            Err(status) => status,
        }
    }
}

pub(super) unsafe extern "win64" fn unwatch(cookie: u64) -> u32 {
    plug::unwatch(cookie)
}

pub(super) unsafe extern "win64" fn tell_target(device: *mut Device, notice: *const u8) -> u32 {
    unsafe { plug::tell_target(device, notice) };
    SUCCESS
}

pub(super) unsafe extern "win64" fn tell_target_later(
    device: *mut Device,
    notice: *const u8,
    routine: Option<unsafe extern "win64" fn(u64)>,
    context: u64,
) -> u32 {
    unsafe {
        plug::tell_target(device, notice);
        if let Some(routine) = routine {
            routine(context);
        }
    }
    SUCCESS
}

unsafe extern "win64" fn look_again(device: *mut u8, item: *mut u8) {
    unsafe {
        plug::look_again(device.cast());
        object::dereference(ptr::NonNull::new_unchecked(device));
        pool::free(item);
    }
}

unsafe extern "win64" fn eject(device: *mut u8, item: *mut u8) {
    unsafe {
        let _ = plug::remove_device(device.cast());
        object::dereference(ptr::NonNull::new_unchecked(device));
        pool::free(item);
    }
}

unsafe fn do_later(device: *mut Device, routine: executive::WorkRoutine) {
    unsafe {
        let item: *mut WorkItem = executive::allocate_work_item(device);
        if !item.is_null() {
            object::reference(ptr::NonNull::new_unchecked(device.cast()));
            executive::queue_work_item(item, routine, 0, item.cast());
        }
    }
}

pub(super) unsafe extern "win64" fn relations_changed(device: *mut Device, kind: u32) {
    const BUS: u32 = 0;
    if kind == BUS {
        unsafe { do_later(device, look_again) };
    }
}

pub(super) unsafe extern "win64" fn synchronous_relations_changed(
    device: *mut Device,
    _kind: u32,
) -> u32 {
    unsafe { plug::look_again(device) };
    SUCCESS
}

pub(super) unsafe extern "win64" fn request_eject(device: *mut Device) {
    unsafe { do_later(device, eject) };
}

pub(super) unsafe extern "win64" fn report_root_device(driver: *mut Driver) -> u32 {
    unsafe {
        let service = Driver::service(driver);
        let name = letters_of(&raw const service);
        let Some(mut id) = Text::new(name.len() + 16) else {
            return INSUFFICIENT_RESOURCES;
        };
        id.add_plain("ROOT\\");
        id.add(name);
        id.add_plain("\\0000");
        let Some(path) = plug::path_of(id.letters()) else {
            return INSUFFICIENT_RESOURCES;
        };
        let made = OpenKey::create(&path, access::ALL);
        status_of(made.and_then(|key| {
            key.write("ConfigFlags", kind::NUMBER, &0_u32.to_le_bytes())?;
            key.write_text("Service", name)
        }))
    }
}

type PowerRoutine = unsafe extern "win64" fn(*mut Device, u8, u64, *mut u8, *const [u64; 2]);

#[repr(C)]
struct PowerRequest {
    routine: Option<PowerRoutine>,
    context: *mut u8,
    device: *mut Device,
    state: u64,
    minor: u8,
}

unsafe extern "win64" fn on_power_done(_: *mut Device, irp: *mut io::Irp, request: u64) -> u32 {
    const MORE_PROCESSING_REQUIRED: u32 = 0xc000_0016;
    let request = request as *mut PowerRequest;
    unsafe {
        let PowerRequest {
            routine,
            context,
            device,
            state,
            minor,
        } = request.read();
        let block = [(*irp).status.into(), (*irp).information];
        if let Some(routine) = routine {
            routine(device, minor, state, context, &raw const block);
        }
        pool::free(request.cast());
        io::free(irp);
    }
    MORE_PROCESSING_REQUIRED
}

pub(super) unsafe extern "win64" fn request_power(
    device: *mut Device,
    minor: u8,
    state: u64,
    routine: Option<PowerRoutine>,
    context: *mut u8,
    to: *mut *mut io::Irp,
) -> u32 {
    const WAITS_TO_WAKE: u8 = 0;
    const OF_DEVICE: u64 = 1;
    const TAG: u32 = u32::from_le_bytes(*b"PowR");
    unsafe {
        let request = pool::allocate(0, size_of::<PowerRequest>(), TAG).cast::<PowerRequest>();
        if request.is_null() {
            return INSUFFICIENT_RESOURCES;
        }
        request.write(PowerRequest {
            routine,
            context,
            device,
            state,
            minor,
        });
        let state = state & u64::from(u32::MAX);
        let parameters = if minor == WAITS_TO_WAKE {
            [state, 0, 0, 0]
        } else {
            [0, OF_DEVICE, state, 0]
        };
        let sent = io::PlugRequest {
            major: io::operation::POWER,
            minor,
            parameters,
        };
        match io::begin_plug(device, &sent, on_power_done, request as u64) {
            Ok((top, irp)) => {
                if let Some(to) = to.as_mut() {
                    *to = irp;
                }
                io::call(top, irp);
                PENDING
            }
            Err(status) => {
                pool::free(request.cast());
                status
            }
        }
    }
}

pub(super) unsafe extern "win64" fn set_power_state(
    device: *mut Device,
    kind: u32,
    state: u32,
) -> u32 {
    const BITS: u32 = 4;
    const MASK: u32 = 0xf;
    const OF_SYSTEM: u32 = 0;
    let shift = if kind == OF_SYSTEM { 0 } else { BITS };
    unsafe {
        let flags = io::power_flags(device);
        let before = *flags >> shift & MASK;
        *flags = *flags & !(MASK << shift) | (state & MASK) << shift;
        before
    }
}
