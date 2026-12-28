use std::arch::asm;
use std::arch::x86_64::__cpuid_count;
use std::sync::LazyLock;

const LINE: usize = 64;

static HAS_UNORDERED_FLUSH: LazyLock<bool> = LazyLock::new(|| {
    const FEATURES: u32 = 7;
    const CLFLUSHOPT: u32 = 1 << 23;
    __cpuid_count(FEATURES, 0).ebx & CLFLUSHOPT != 0
});

/// Writes what the caches of the processor hold of `memory` back and forgets
/// it, for devices that do not look into them.
pub(crate) fn write_back(memory: &[u8]) {
    let range = memory.as_ptr_range();
    let lines = (range.start.addr() & !(LINE - 1)..range.end.addr()).step_by(LINE);
    if *HAS_UNORDERED_FLUSH {
        for line in lines {
            unsafe { asm!("clflushopt [{}]", in(reg) line, options(nostack, preserves_flags)) };
        }
    } else {
        for line in lines {
            unsafe { asm!("clflush [{}]", in(reg) line, options(nostack, preserves_flags)) };
        }
    }
    unsafe { asm!("mfence", options(nostack, preserves_flags)) };
}
