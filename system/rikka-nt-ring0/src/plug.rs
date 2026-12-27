mod bus;
mod interfaces;
mod requests;

use core::cell::Cell;
use core::ptr::{self, NonNull};

use rikka_nt_executive::Tag;
use rikka_nt_ring0_abi::{FoundDevice, Service};

use crate::driver::Driver;
use crate::io::{self, Device};
use crate::keys::OpenKey;
use crate::level::Spin;
use crate::list;
use crate::status::{INSUFFICIENT_RESOURCES, INVALID_DEVICE_REQUEST};
use crate::text::{Text, hexadecimal, is_separator};
use crate::{log, machine, memory};
pub(crate) use interfaces::{
    Interface, Wish, change_state, enabled_in, find_interface, key_of_interface, register,
    tell_target, unwatch, watch,
};
use requests::{Capabilities, Ids, Related, id_kind, minor, relation};

const TAG: Tag = Tag(u32::from_le_bytes(*b"PnpN"));
const DEVICES: &str = "\\Registry\\Machine\\System\\CurrentControlSet\\Enum\\";

pub(crate) struct Node {
    next: *mut Node,
    device: *mut Device,
    parent: *mut Device,
    driver: *mut Driver,
    pub(crate) id: Text,
    is_started: bool,
    is_seen: Cell<bool>,
}

struct Nodes(*mut Node);

unsafe impl Send for Nodes {}

static NODES: Spin<Nodes> = Spin::new(Nodes(ptr::null_mut()));

pub(crate) fn path_of(id: &[u16]) -> Option<Text> {
    let mut path = Text::new(DEVICES.len() + id.len())?;
    path.add_plain(DEVICES);
    path.add(id);
    Some(path)
}

pub(crate) fn key_of(id: &[u16], access: u32) -> Result<OpenKey, u32> {
    OpenKey::open(&path_of(id).ok_or(INSUFFICIENT_RESOURCES)?, access)
}

pub(crate) unsafe fn node_of<'a>(device: *mut Device) -> Option<&'a mut Node> {
    if device.is_null() {
        return None;
    }
    unsafe { (io::node_place(device).read() as *mut Node).as_mut() }
}

fn find(is_wanted: impl Fn(&Node) -> bool) -> *mut Node {
    let nodes = NODES.lock();
    let mut at = nodes.0;
    unsafe {
        while !at.is_null() && !is_wanted(&*at) {
            at = (*at).next;
        }
    }
    at
}

unsafe fn adopt(device: *mut Device, parent: *mut Device, id: Text) -> Result<*mut Node, u32> {
    let made = memory::take(size_of::<Node>(), TAG).ok_or(INSUFFICIENT_RESOURCES)?;
    let node = made.cast::<Node>().as_ptr();
    unsafe {
        node.write(Node {
            next: ptr::null_mut(),
            device,
            parent,
            driver: ptr::null_mut(),
            id,
            is_started: false,
            is_seen: Cell::new(true),
        });
        io::node_place(device).write(node as u64);
        let mut nodes = NODES.lock();
        (*node).next = nodes.0;
        nodes.0 = node;
    }
    Ok(node)
}

unsafe fn disown(node: *mut Node) {
    unsafe {
        {
            let mut nodes = NODES.lock();
            list::unlink(&raw mut nodes.0, node, |node| &raw mut (*node).next);
        }
        io::node_place((*node).device).write(0);
        node.drop_in_place();
        memory::give_back(NonNull::new_unchecked(node.cast()));
    }
}

unsafe fn make_root_device(id: &[u16]) -> Result<*mut Node, u32> {
    const CONTROLLER: u32 = 4;
    let bus = bus::driver().ok_or(INSUFFICIENT_RESOURCES)?;
    unsafe {
        let device = io::create(bus, 0, ptr::null(), CONTROLLER, io::NAMES_ITSELF, false)?;
        io::mark_enumerated(device);
        let id = Text::of(id).ok_or(INSUFFICIENT_RESOURCES)?;
        adopt(device, ptr::null_mut(), id)
    }
}

pub(crate) unsafe fn add(driver: *mut Driver, device: *mut Device, id: &[u16]) -> Result<u64, u32> {
    let add_device = unsafe { Driver::add_device(driver) }.ok_or(INVALID_DEVICE_REQUEST)?;
    let is_new = device.is_null();
    unsafe {
        let node = if is_new {
            if !find(|node| node.id.is(id)).is_null() {
                return Ok(0);
            }
            make_root_device(id)?
        } else {
            ptr::from_mut(node_of(device).ok_or(INVALID_DEVICE_REQUEST)?)
        };
        let device = (*node).device;
        let status = add_device(driver, device);
        let begun = if io::is_error(status) {
            Err(status)
        } else {
            (*node).driver = driver;
            start(node)
        };
        if let Err(status) = begun {
            log!("device {} did not start: {status:#x}", (*node).id);
            let _ = requests::send(device, minor::REMOVE, [0; 4]);
            (*node).driver = ptr::null_mut();
            if is_new {
                disown(node);
                io::delete(device);
            }
            return Err(status);
        }
        log!("device {} started", (*node).id);
        Ok(device as u64)
    }
}

unsafe fn start(node: *mut Node) -> Result<(), u32> {
    unsafe {
        let device = (*node).device;
        let _ = requests::capabilities(device);
        let _ = requests::send(device, minor::FILTER_REQUIREMENTS, [0; 4]);
        requests::send(device, minor::START, [0; 4])?;
        (*node).is_started = true;
        let _ = requests::send(device, minor::STATE, [0; 4]);
        look_below(node);
    }
    Ok(())
}

fn hash(letters: &[u16]) -> u64 {
    const START: u32 = 0x811c_9dc5;
    const PRIME: u32 = 0x0100_0193;
    let hashed = letters.iter().fold(START, |hash, &letter| {
        (hash ^ u32::from(letter)).wrapping_mul(PRIME)
    });
    hashed.into()
}

unsafe fn name_of_child(parent: &Node, child: *mut Device) -> Option<(Text, bool)> {
    unsafe {
        let capabilities = requests::capabilities(child).ok();
        let has = |flag: u32| capabilities.is_some_and(|known| known.flags & flag != 0);
        let device = Ids::of(child, id_kind::DEVICE);
        let instance = Ids::of(child, id_kind::INSTANCE);
        let instance = match instance.first() {
            [] => &[b'0' as u16][..],
            instance => instance,
        };
        let is_known = !device.first().is_empty();
        let separator = [b'\\' as u16];
        let id = if has(Capabilities::IS_UNIQUE) {
            Text::joined(&[device.first(), &separator, instance])
        } else {
            let above = hexadecimal::<8>(hash(parent.id.letters()));
            let ampersand = [b'&' as u16];
            let parts = [device.first(), &separator, &above, &ampersand, instance];
            Text::joined(&parts)
        };
        id.filter(|_| is_known)
            .map(|id| (id, has(Capabilities::WORKS_RAW)))
    }
}

fn span(letters: &[u16]) -> [u64; 2] {
    [letters.as_ptr() as u64, size_of_val(letters) as u64]
}

unsafe fn begin_child(parent: *mut Node, child: *mut Device) -> Option<()> {
    unsafe {
        io::mark_enumerated(child);
        let (id, works_raw) = name_of_child(&*parent, child)?;
        let hardware = Ids::of(child, id_kind::HARDWARE);
        let compatible = Ids::of(child, id_kind::COMPATIBLE);
        let node = adopt(child, (*parent).device, id).ok()?;
        let found = FoundDevice {
            device: child as u64,
            id: span((*node).id.letters()),
            parent: span((*parent).id.letters()),
            hardware: span(hardware.all()),
            compatible: span(compatible.all()),
        };
        let place = (&raw const found) as u64;
        let begun = machine::serve_waiting(Service::DeviceFound, [place, 0, 0]);
        let is_driven = begun.is_ok_and(|begun| begun != 0);
        if !is_driven && works_raw {
            let _ = start(node);
        }
    }
    Some(())
}

unsafe fn look_below(parent: *mut Node) {
    unsafe {
        let device = (*parent).device;
        let is_below = |node: &Node| ptr::eq(node.parent, device);
        let children = Related::of(device, relation::BUS);
        let _ = find(|node| {
            if is_below(node) {
                node.is_seen.set(children.devices().contains(&node.device));
            }
            false
        });
        for &child in children.devices() {
            if node_of(child).is_none() {
                let _ = begin_child(parent, child);
            }
        }
        loop {
            let gone = find(|node| is_below(node) && !node.is_seen.get());
            if gone.is_null() {
                break;
            }
            let _ = requests::send((*gone).device, minor::SURPRISE_REMOVAL, [0; 4]);
            remove(gone);
        }
    }
}

pub(crate) unsafe fn look_again(device: *mut Device) {
    if let Some(node) = unsafe { node_of(device) }.filter(|node| node.is_started) {
        unsafe { look_below(node) };
    }
}

unsafe fn remove(node: *mut Node) {
    unsafe {
        let device = (*node).device;
        loop {
            let below = find(|other| ptr::eq(other.parent, device));
            if below.is_null() {
                break;
            }
            remove(below);
        }
        interfaces::end_all_of(device);
        let is_of_bus = (*node).parent.is_null();
        let id = span((*node).id.letters());
        let _ = machine::serve(Service::DeviceGone, [id[0], id[1], 0, 0]);
        disown(node);
        let _ = requests::send(device, minor::REMOVE, [0; 4]);
        if is_of_bus {
            io::delete(device);
        }
    }
}

pub(crate) unsafe fn remove_device(device: *mut Device) -> Result<(), u32> {
    unsafe {
        let node = ptr::from_mut(node_of(device).ok_or(INVALID_DEVICE_REQUEST)?);
        if let Err(status) = requests::send(device, minor::QUERY_REMOVE, [0; 4]) {
            let _ = requests::send(device, minor::CANCEL_REMOVE, [0; 4]);
            return Err(status);
        }
        remove(node);
    }
    Ok(())
}

pub(crate) unsafe fn remove_named(id: &[u16]) -> Result<(), u32> {
    const NO_SUCH_DEVICE: u32 = 0xc000_000e;
    let node = find(|node| node.id.is(id));
    if node.is_null() {
        return Err(NO_SUCH_DEVICE);
    }
    unsafe { remove_device((*node).device) }
}

pub(crate) unsafe fn remove_all_of(driver: *mut Driver) -> Result<(), u32> {
    loop {
        let node = find(|node| ptr::eq(node.driver, driver));
        if node.is_null() {
            return Ok(());
        }
        unsafe { remove_device((*node).device) }?;
    }
}

pub(crate) fn enumerator(id: &[u16]) -> &[u16] {
    let end = id.iter().position(|&letter| is_separator(letter));
    &id[..end.unwrap_or(id.len())]
}
