use core::arch::asm;

const INTERRUPTS_ENABLED: u64 = 1 << 9;
const GLOBAL_PAGES: u64 = 1 << 7;

pub(crate) mod model_register {
    pub(crate) const APIC_BASE: u32 = 0x1b;
    pub(crate) const TIMER_DEADLINE: u32 = 0x6e0;
    pub(crate) const GS_BASE: u32 = 0xc000_0101;
}

pub(crate) fn read_register(number: u32) -> u64 {
    let (low, high): (u32, u32);
    unsafe {
        asm!("rdmsr", in("ecx") number, out("eax") low, out("edx") high, options(nomem, nostack));
    }
    u64::from(high) << 32 | u64::from(low)
}

pub(crate) unsafe fn write_register(number: u32, value: u64) {
    unsafe {
        asm!(
            "wrmsr",
            in("ecx") number,
            in("eax") value as u32,
            in("edx") (value >> 32) as u32,
            options(nostack),
        );
    }
}

pub(crate) fn priority() -> u64 {
    let level: u64;
    unsafe { asm!("mov {}, cr8", out(reg) level, options(nomem, nostack)) };
    level
}

pub(crate) unsafe fn set_priority(level: u64) {
    unsafe { asm!("mov cr8, {}", in(reg) level, options(nostack)) };
}

pub(crate) fn fault_address() -> u64 {
    let address: u64;
    unsafe { asm!("mov {}, cr2", out(reg) address, options(nomem, nostack)) };
    address
}

pub(crate) fn tables() -> u64 {
    let root: u64;
    unsafe { asm!("mov {}, cr3", out(reg) root, options(nomem, nostack)) };
    root
}

pub(crate) mod control {
    pub(crate) const OPENS_SEGMENT_BASES: u64 = 1 << 16;
    pub(crate) const KEEPS_EXTENDED_REGISTERS: u64 = 1 << 18;
}

pub(crate) fn has_turned_on(ability: u64) -> bool {
    let turned_on: u64;
    unsafe { asm!("mov {}, cr4", out(reg) turned_on, options(nomem, nostack)) };
    turned_on & ability != 0
}

pub(crate) unsafe fn set_tables(root: u64) {
    unsafe { asm!("mov cr3, {}", in(reg) root, options(nostack)) };
}

pub(crate) fn forget_page(address: u64) {
    unsafe { asm!("invlpg [{}]", in(reg) address, options(nostack)) };
}

pub(crate) fn forget_all_pages() {
    unsafe {
        asm!(
            "mov {old}, cr4",
            "mov {new}, {old}",
            "and {new}, {mask}",
            "mov cr4, {new}",
            "mov cr4, {old}",
            old = out(reg) _,
            new = out(reg) _,
            mask = in(reg) !GLOBAL_PAGES,
            options(nostack),
        );
    }
}

#[derive(Debug)]
pub(crate) struct Uninterrupted {
    were_enabled: bool,
}

impl Uninterrupted {
    pub(crate) fn begin() -> Self {
        let flags: u64;
        unsafe { asm!("pushfq", "pop {}", "cli", out(reg) flags) };
        Self {
            were_enabled: flags & INTERRUPTS_ENABLED != 0,
        }
    }
}

impl Drop for Uninterrupted {
    fn drop(&mut self) {
        if self.were_enabled {
            unsafe { enable_interrupts() };
        }
    }
}

pub(crate) unsafe fn enable_interrupts() {
    unsafe { asm!("sti", options(nostack)) };
}

pub(crate) unsafe fn disable_interrupts() {
    unsafe { asm!("cli", options(nostack)) };
}

pub(crate) unsafe fn wait_for_interrupt() {
    unsafe { asm!("sti", "hlt", options(nostack)) };
}
