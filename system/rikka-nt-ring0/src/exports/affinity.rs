use crate::processor;
use crate::status::{BUFFER_TOO_SMALL, INVALID_PARAMETER};

const FIRST_LEN: u16 = 1;
const BITS: u32 = u64::BITS;

#[repr(C)]
pub(super) struct Affinity {
    count: u16,
    room: u16,
    reserved: u32,
    groups: [u64; 1],
}

#[repr(C)]
pub(super) struct GroupAffinity {
    pub(super) processors: u64,
    pub(super) group: u16,
    reserved: [u16; 3],
}

impl Affinity {
    pub(super) unsafe fn first_group(this: *const Self) -> u64 {
        unsafe {
            if (*this).count == 0 {
                0
            } else {
                (*this).groups[0]
            }
        }
    }
}

impl GroupAffinity {
    pub(super) fn of(processors: u64) -> Self {
        Self {
            processors,
            group: 0,
            reserved: [0; 3],
        }
    }
}

pub(super) unsafe extern "win64" fn add(affinity: *mut Affinity, number: u32) {
    if number < BITS {
        unsafe {
            (*affinity).count = (*affinity).count.max(FIRST_LEN);
            (*affinity).groups[0] |= 1 << number;
        }
    }
}

pub(super) unsafe extern "win64" fn remove(affinity: *mut Affinity, number: u32) {
    if number < BITS {
        unsafe { (*affinity).groups[0] &= !(1 << number) };
    }
}

pub(super) unsafe extern "win64" fn has(affinity: *const Affinity, number: u32) -> u8 {
    let holds = number < BITS && unsafe { Affinity::first_group(affinity) } & 1 << number != 0;
    holds.into()
}

pub(super) unsafe extern "win64" fn active(affinity: *mut Affinity) -> u32 {
    unsafe {
        if (*affinity).room < FIRST_LEN {
            return INVALID_PARAMETER;
        }
        (*affinity).count = FIRST_LEN;
        (*affinity).groups[0] = processor::all_mask();
    }
    0
}

pub(super) unsafe extern "win64" fn of_processor(affinity: *mut GroupAffinity, number: u32) {
    unsafe { affinity.write(GroupAffinity::of(1 << (number % BITS))) };
}

pub(super) unsafe extern "win64" fn group_has(affinity: *const GroupAffinity, number: u32) -> u8 {
    let holds = number < BITS
        && unsafe { (*affinity).group == 0 && (*affinity).processors & 1 << number != 0 };
    holds.into()
}

pub(super) extern "win64" fn count_of_node(node: u16) -> u32 {
    if node == 0 { processor::online() } else { 0 }
}

pub(super) unsafe extern "win64" fn of_node(
    node: u16,
    affinities: *mut GroupAffinity,
    room: u16,
    count: *mut u16,
) -> u32 {
    if node != 0 {
        return INVALID_PARAMETER;
    }
    unsafe {
        count.write(FIRST_LEN);
        if room < FIRST_LEN {
            return BUFFER_TOO_SMALL;
        }
        affinities.write(GroupAffinity::of(processor::all_mask()));
    }
    0
}
