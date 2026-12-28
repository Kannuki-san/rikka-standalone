use rikka_nt_executive::Tag;

use super::requests::{Capabilities, id_kind, minor, relation, tell_relation};
use super::{Node, key_of};
use crate::driver::{self, Driver};
use crate::io::{self, Device, Irp, operation};
use crate::keys::access;
use crate::level::Spin;
use crate::memory;
use crate::status::{INSUFFICIENT_RESOURCES, INVALID_DEVICE_REQUEST, NOT_SUPPORTED, SUCCESS};
use crate::text::is_separator;

const TAG: Tag = Tag(u32::from_le_bytes(*b"PnpI"));
const DRIVER_NAME: &str = "\\Driver\\PnpManager";

struct Bus(*mut Driver);

unsafe impl Send for Bus {}

static BUS: Spin<Bus> = Spin::new(Bus(core::ptr::null_mut()));

pub(super) fn driver() -> Option<*mut Driver> {
    let known = BUS.lock().0;
    if !known.is_null() {
        return Some(known);
    }
    let made = driver::built_in(DRIVER_NAME, serve)?;
    let mut bus = BUS.lock();
    if bus.0.is_null() {
        bus.0 = made;
    }
    Some(bus.0)
}

unsafe fn tell_text(irp: *mut Irp, parts: &[&[u16]]) -> u32 {
    let count: usize = parts.iter().map(|part| part.len()).sum();
    let Some(made) = memory::take((count + 1) * size_of::<u16>(), TAG) else {
        return INSUFFICIENT_RESOURCES;
    };
    let letters = made.cast::<u16>().as_ptr();
    unsafe {
        for (at, &letter) in parts.iter().copied().flatten().enumerate() {
            letters.add(at).write(letter);
        }
        letters.add(count).write(0);
        (*irp).information = letters as u64;
    }
    SUCCESS
}

unsafe fn tell_id(irp: *mut Irp, node: &Node, kind: u64) -> u32 {
    let id = node.id.letters();
    let end = id.iter().rposition(|&letter| is_separator(letter));
    let end = end.unwrap_or(id.len());
    let listed = |name: &str| {
        let key = key_of(id, access::READS);
        let value = key.and_then(|key| key.read(name));
        match value {
            Ok(value) => unsafe { tell_text(irp, &[value.letters()]) },
            Err(_) => NOT_SUPPORTED,
        }
    };
    match kind {
        id_kind::DEVICE => unsafe { tell_text(irp, &[&id[..end]]) },
        id_kind::INSTANCE => unsafe { tell_text(irp, &[id.get(end + 1..).unwrap_or(&[])]) },
        id_kind::HARDWARE => listed("HardwareID"),
        id_kind::COMPATIBLE => listed("CompatibleIDs"),
        _ => NOT_SUPPORTED,
    }
}

unsafe fn tell_capabilities(place: u64) -> u32 {
    const WORKS: u32 = 1;
    const IS_OFF: u32 = 4;
    let capabilities = place as *mut Capabilities;
    unsafe {
        (*capabilities).flags |= Capabilities::IS_UNIQUE;
        (*capabilities).states = [0, WORKS, IS_OFF, IS_OFF, IS_OFF, IS_OFF, IS_OFF];
    }
    SUCCESS
}

unsafe fn plug(device: *mut Device, irp: *mut Irp) -> u32 {
    unsafe {
        let location = Irp::location(irp);
        let [first, ..] = (*location).parameters;
        match (*location).minor {
            minor::START
            | minor::QUERY_REMOVE
            | minor::REMOVE
            | minor::CANCEL_REMOVE
            | minor::STOP
            | minor::QUERY_STOP
            | minor::CANCEL_STOP
            | minor::SURPRISE_REMOVAL
            | minor::EJECT
            | minor::STATE => SUCCESS,
            minor::CAPABILITIES => tell_capabilities(first),
            minor::RELATIONS if first == relation::TARGET => tell_relation(irp, device),
            minor::ID => match super::node_of(device) {
                Some(node) => tell_id(irp, node, first),
                None => NOT_SUPPORTED,
            },
            _ => (*irp).status,
        }
    }
}

unsafe extern "win64" fn serve(device: *mut Device, irp: *mut Irp) -> u32 {
    unsafe {
        let status = match (*Irp::location(irp)).major {
            operation::PLUG => plug(device, irp),
            operation::POWER => SUCCESS,
            operation::CREATE | operation::CLOSE | operation::CLEANUP => SUCCESS,
            _ => INVALID_DEVICE_REQUEST,
        };
        (*irp).status = status;
        io::complete(irp);
        status
    }
}
