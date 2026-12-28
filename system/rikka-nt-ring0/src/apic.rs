use crate::cpu::{model_register, read_register, write_register};

pub(crate) const SPURIOUS: u8 = 0xff;
pub(crate) const FORGET_PAGES: u8 = 0xe1;
pub(crate) const BROADCAST: u8 = 0xe2;
pub(crate) const CLOCK: u8 = 0xd1;
pub(crate) const DISPATCH: u8 = 0x2f;
pub(crate) const ASYNCHRONOUS: u8 = 0x1f;

const END: u32 = 0x80b;
const SPURIOUS_VECTOR: u32 = 0x80f;
const COMMAND: u32 = 0x830;
const TIMER: u32 = 0x832;
const TO_ITSELF: u32 = 0x83f;
const DESTINATION_SHIFT: u32 = 32;

const EXTENDED: u64 = 1 << 10;
const ENABLED: u64 = 1 << 11;
const ACCEPTS: u64 = 1 << 8;
const BY_DEADLINE: u64 = 2 << 17;
const ALL_OTHERS: u64 = 3 << 18;

pub(crate) fn enable() {
    let base = read_register(model_register::APIC_BASE);
    unsafe {
        write_register(model_register::APIC_BASE, base | EXTENDED | ENABLED);
        write_register(SPURIOUS_VECTOR, ACCEPTS | u64::from(SPURIOUS));
        write_register(TIMER, BY_DEADLINE | u64::from(CLOCK));
    }
}

pub(crate) fn finish() {
    unsafe { write_register(END, 0) };
}

pub(crate) fn interrupt_others(vector: u8) {
    unsafe { write_register(COMMAND, ALL_OTHERS | u64::from(vector)) };
}

pub(crate) fn interrupt(processor: u32, vector: u8) {
    let command = u64::from(processor) << DESTINATION_SHIFT | u64::from(vector);
    unsafe { write_register(COMMAND, command) };
}

pub(crate) fn interrupt_unmaskably(processor: u32) {
    const UNMASKABLE: u64 = 4 << 8;
    let command = u64::from(processor) << DESTINATION_SHIFT | UNMASKABLE;
    unsafe { write_register(COMMAND, command) };
}

pub(crate) fn interrupt_itself(vector: u8) {
    unsafe { write_register(TO_ITSELF, vector.into()) };
}

pub(crate) fn wake_at(counter: u64) {
    unsafe { write_register(model_register::TIMER_DEADLINE, counter) };
}
