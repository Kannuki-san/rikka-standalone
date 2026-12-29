use std::arch::asm;
use std::sync::atomic::{AtomicU8, AtomicU16, AtomicU32, AtomicU64, Ordering};

const ADDRESS: u64 = u64::MAX >> 8;

pub(crate) const fn without_tag(address: u64) -> u64 {
    address & ADDRESS
}

pub(crate) unsafe fn read(address: u64, size: u8) -> u64 {
    let address = without_tag(address);
    unsafe {
        match size {
            0 => (address as *const u8).read_volatile().into(),
            1 => (address as *const u16).read_unaligned().into(),
            2 => (address as *const u32).read_unaligned().into(),
            _ => (address as *const u64).read_unaligned(),
        }
    }
}

pub(crate) unsafe fn write(address: u64, size: u8, value: u64) {
    let address = without_tag(address);
    unsafe {
        match size {
            0 => (address as *mut u8).write_volatile(value as u8),
            1 => (address as *mut u16).write_unaligned(value as u16),
            2 => (address as *mut u32).write_unaligned(value as u32),
            _ => (address as *mut u64).write_unaligned(value),
        }
    }
}

pub(crate) unsafe fn read_vector(address: u64, size: u8) -> u128 {
    let address = without_tag(address);
    match size {
        4 => unsafe { (address as *const u128).read_unaligned() },
        size => unsafe { read(address, size).into() },
    }
}

pub(crate) unsafe fn write_vector(address: u64, size: u8, value: u128) {
    let address = without_tag(address);
    match size {
        4 => unsafe { (address as *mut u128).write_unaligned(value) },
        size => unsafe { write(address, size, value as u64) },
    }
}

pub(crate) unsafe fn compare_exchange(address: u64, size: u8, expected: u64, new: u64) -> u64 {
    let address = without_tag(address);
    macro_rules! exchange {
        ($atomic:ty, $kind:ty) => {{
            let place = unsafe { <$atomic>::from_ptr(address as *mut $kind) };
            let (expected, new) = (expected as $kind, new as $kind);
            match place.compare_exchange(expected, new, Ordering::SeqCst, Ordering::SeqCst) {
                Ok(before) | Err(before) => before as u64,
            }
        }};
    }
    match size {
        0 => exchange!(AtomicU8, u8),
        1 => exchange!(AtomicU16, u16),
        2 => exchange!(AtomicU32, u32),
        _ => exchange!(AtomicU64, u64),
    }
}

pub(crate) unsafe fn compare_exchange_pair(address: u64, expected: u128, new: u128) -> u128 {
    let address = without_tag(address);
    let (low, high): (u64, u64);
    unsafe {
        asm!(
            "xchg rsi, rbx",
            "lock cmpxchg16b [{address}]",
            "mov rbx, rsi",
            address = in(reg) address,
            inout("rsi") new as u64 => _,
            in("rcx") (new >> 64) as u64,
            inlateout("rax") expected as u64 => low,
            inlateout("rdx") (expected >> 64) as u64 => high,
            options(nostack),
        );
    }
    u128::from(low) | u128::from(high) << 64
}

pub(crate) unsafe fn update(address: u64, size: u8, change: impl Fn(u64) -> u64) -> u64 {
    let mut before = unsafe { read(address, size) };
    loop {
        let found = unsafe { compare_exchange(address, size, before, change(before)) };
        if found == before {
            return before;
        }
        before = found;
    }
}
