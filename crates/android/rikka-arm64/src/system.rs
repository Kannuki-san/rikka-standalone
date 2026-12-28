use crate::cpu::{Cpu, Flags};

const fn register(op0: u16, op1: u16, crn: u16, crm: u16, op2: u16) -> u16 {
    op0 << 14 | op1 << 11 | crn << 7 | crm << 3 | op2
}

const THREAD: u16 = register(3, 3, 13, 0, 2);
const THREAD_READ_ONLY: u16 = register(3, 3, 13, 0, 3);
const FLAGS: u16 = register(3, 3, 4, 2, 0);
const FLOAT_CONTROL: u16 = register(3, 3, 4, 4, 0);
const FLOAT_STATUS: u16 = register(3, 3, 4, 4, 1);
const CACHE_TYPE: u16 = register(3, 3, 0, 0, 1);
const ZERO_BLOCK: u16 = register(3, 3, 0, 0, 7);
const COUNTER_FREQUENCY: u16 = register(3, 3, 14, 0, 0);
const COUNTER_PHYSICAL: u16 = register(3, 3, 14, 0, 1);
const COUNTER: u16 = register(3, 3, 14, 0, 2);
const COUNTER_PHYSICAL_ORDERED: u16 = register(3, 3, 14, 0, 5);
const COUNTER_ORDERED: u16 = register(3, 3, 14, 0, 6);
const MAIN_IDENTITY: u16 = register(3, 0, 0, 0, 0);
const PROCESSOR_FEATURES: u16 = register(3, 0, 0, 4, 0);
const INSTRUCTION_FEATURES: u16 = register(3, 0, 0, 6, 0);

/// Lines of 64 bytes, for both kinds of cache.
const CACHES: u64 = 0x8444_c004;
/// Blocks of 64 bytes.
const BLOCK: u64 = 4;
/// Numbers with a point and vectors, without half precision.
const FLOATS_AND_VECTORS: u64 = 0;
/// The ciphers, the checksums, the digests, atomics and rounding doublings.
const INSTRUCTIONS: u64 = 2 << 4 | 1 << 8 | 1 << 12 | 1 << 16 | 2 << 20 | 1 << 28 | 1 << 44;
const IDENTITY: u64 = 0x410f_d0c0;
const FREQUENCY: u64 = 1_000_000_000;

/// What the bits of the kernel say this processor can do.
pub const CAPABILITIES: u64 = {
    let bits = [0, 1, 2, 3, 4, 5, 6, 7, 8, 11, 12, 15, 20];
    let mut all = 0;
    let mut index = 0;
    while index < bits.len() {
        all |= 1 << bits[index];
        index += 1;
    }
    all
};

/// Nanoseconds of a clock that never stands still.
pub(crate) fn time() -> u64 {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
    now.tv_sec as u64 * FREQUENCY + now.tv_nsec as u64
}

pub(crate) fn read(cpu: &Cpu, register: u16) -> u64 {
    match register {
        THREAD => cpu.thread,
        THREAD_READ_ONLY => 0,
        FLAGS => u64::from(cpu.flags.bits()) << 28,
        FLOAT_CONTROL => cpu.fpcr.into(),
        FLOAT_STATUS => cpu.fpsr.into(),
        CACHE_TYPE => CACHES,
        ZERO_BLOCK => BLOCK,
        COUNTER_FREQUENCY => FREQUENCY,
        COUNTER | COUNTER_PHYSICAL | COUNTER_ORDERED | COUNTER_PHYSICAL_ORDERED => time(),
        MAIN_IDENTITY => IDENTITY,
        PROCESSOR_FEATURES => FLOATS_AND_VECTORS,
        INSTRUCTION_FEATURES => INSTRUCTIONS,
        _ => 0,
    }
}

pub(crate) fn write(cpu: &mut Cpu, register: u16, value: u64) {
    match register {
        THREAD => cpu.thread = value,
        FLAGS => cpu.flags = Flags::from_bits((value >> 28) as u8 & 15),
        FLOAT_CONTROL => cpu.fpcr = value as u32,
        FLOAT_STATUS => cpu.fpsr = value as u32,
        _ => {}
    }
}
