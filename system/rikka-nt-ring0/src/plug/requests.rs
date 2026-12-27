use core::ptr::NonNull;

use crate::io::{self, Device, Irp, PlugRequest, operation};
use crate::status::INSUFFICIENT_RESOURCES;
use crate::{memory, object};

pub(super) mod minor {
    pub(crate) const START: u8 = 0;
    pub(crate) const QUERY_REMOVE: u8 = 1;
    pub(crate) const REMOVE: u8 = 2;
    pub(crate) const CANCEL_REMOVE: u8 = 3;
    pub(crate) const STOP: u8 = 4;
    pub(crate) const QUERY_STOP: u8 = 5;
    pub(crate) const CANCEL_STOP: u8 = 6;
    pub(crate) const RELATIONS: u8 = 7;
    pub(crate) const CAPABILITIES: u8 = 9;
    pub(crate) const FILTER_REQUIREMENTS: u8 = 0xd;
    pub(crate) const EJECT: u8 = 0x11;
    pub(crate) const ID: u8 = 0x13;
    pub(crate) const STATE: u8 = 0x14;
    pub(crate) const SURPRISE_REMOVAL: u8 = 0x17;
}

pub(super) mod relation {
    pub(crate) const BUS: u64 = 0;
    pub(crate) const TARGET: u64 = 4;
}

pub(super) mod id_kind {
    pub(crate) const DEVICE: u64 = 0;
    pub(crate) const HARDWARE: u64 = 1;
    pub(crate) const COMPATIBLE: u64 = 2;
    pub(crate) const INSTANCE: u64 = 3;
}

#[derive(Clone, Copy)]
#[repr(C)]
pub(super) struct Capabilities {
    len: u16,
    version: u16,
    pub(super) flags: u32,
    address: u32,
    number: u32,
    pub(super) states: [u32; 7],
    wakes_system: u32,
    wakes_device: u32,
    latencies: [u32; 3],
}

const _: () = assert!(size_of::<Capabilities>() == 0x40);

impl Capabilities {
    pub(super) const IS_UNIQUE: u32 = 1 << 6;
    pub(super) const WORKS_RAW: u32 = 1 << 8;

    fn unknown() -> Self {
        Self {
            len: size_of::<Self>() as u16,
            version: 1,
            flags: 0,
            address: u32::MAX,
            number: u32::MAX,
            states: [0; 7],
            wakes_system: 0,
            wakes_device: 0,
            latencies: [0; 3],
        }
    }
}

pub(super) unsafe fn send(
    device: *mut Device,
    minor: u8,
    parameters: [u64; 4],
) -> Result<u64, u32> {
    let request = PlugRequest {
        major: operation::PLUG,
        minor,
        parameters,
    };
    unsafe { io::send_plug(device, &request) }
}

pub(super) unsafe fn capabilities(device: *mut Device) -> Result<Capabilities, u32> {
    let mut known = Capabilities::unknown();
    let place = (&raw mut known) as u64;
    unsafe { send(device, minor::CAPABILITIES, [place, 0, 0, 0]) }?;
    Ok(known)
}

#[repr(C)]
struct Relations {
    count: u32,
    first: *mut Device,
}

pub(super) struct Related(Option<NonNull<Relations>>);

impl Related {
    pub(super) unsafe fn of(device: *mut Device, kind: u64) -> Self {
        let found = unsafe { send(device, minor::RELATIONS, [kind, 0, 0, 0]) };
        Self(NonNull::new(found.unwrap_or(0) as *mut Relations))
    }

    pub(super) fn devices(&self) -> &[*mut Device] {
        self.0.map_or(&[], |relations| unsafe {
            let relations = relations.as_ptr();
            let count = (*relations).count as usize;
            core::slice::from_raw_parts(&raw const (*relations).first, count)
        })
    }
}

impl Drop for Related {
    fn drop(&mut self) {
        for &device in self.devices() {
            if let Some(device) = NonNull::new(device.cast()) {
                unsafe { object::dereference(device) };
            }
        }
        if let Some(relations) = self.0 {
            unsafe { memory::give_back(relations.cast()) };
        }
    }
}

pub(super) unsafe fn tell_relation(irp: *mut Irp, device: *mut Device) -> u32 {
    const TAG: rikka_nt_executive::Tag = rikka_nt_executive::Tag(u32::from_le_bytes(*b"PnpR"));
    let Some(made) = memory::take(size_of::<Relations>(), TAG) else {
        return INSUFFICIENT_RESOURCES;
    };
    unsafe {
        object::reference(NonNull::new_unchecked(device.cast()));
        made.cast::<Relations>().write(Relations {
            count: 1,
            first: device,
        });
        (*irp).information = made.as_ptr() as u64;
    }
    0
}

pub(super) struct Ids(Option<NonNull<u16>>);

impl Ids {
    pub(super) unsafe fn of(device: *mut Device, kind: u64) -> Self {
        let found = unsafe { send(device, minor::ID, [kind, 0, 0, 0]) };
        Self(NonNull::new(found.unwrap_or(0) as *mut u16))
    }

    pub(super) fn first(&self) -> &[u16] {
        self.0.map_or(&[], |letters| unsafe {
            crate::text::letters_until_end(letters.as_ptr())
        })
    }

    pub(super) fn all(&self) -> &[u16] {
        self.0.map_or(&[], |letters| unsafe {
            let letters = letters.as_ptr();
            let mut len = 0;
            while letters.add(len).read() != 0 {
                len += crate::text::letters_until_end(letters.add(len)).len() + 1;
            }
            core::slice::from_raw_parts(letters, len)
        })
    }
}

impl Drop for Ids {
    fn drop(&mut self) {
        if let Some(letters) = self.0 {
            unsafe { memory::give_back(letters.cast()) };
        }
    }
}
