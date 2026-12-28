use kvm_bindings::{CpuId, KVM_MP_STATE_RUNNABLE, kvm_mp_state, kvm_regs, kvm_segment};
use kvm_ioctls::{VcpuFd, VmFd};
use rikka_nt_ring0_abi::selector;

use crate::Result;
use crate::error::failed_to;

const PROTECTED: u64 = 1;
const MONITORS_COPROCESSOR: u64 = 1 << 1;
const EXTENSION_TYPE: u64 = 1 << 4;
const NUMERIC_ERRORS: u64 = 1 << 5;
const HONOURS_READ_ONLY: u64 = 1 << 16;
const PAGED: u64 = 1 << 31;

const PHYSICAL_EXTENSION: u64 = 1 << 5;
const GLOBAL_PAGES: u64 = 1 << 7;
const SAVES_SSE: u64 = 1 << 9;
const SSE_EXCEPTIONS: u64 = 1 << 10;

const SYSTEM_CALLS: u64 = 1;
const LONG_MODE: u64 = 1 << 8 | 1 << 10;
const NO_EXECUTE: u64 = 1 << 11;

const FEATURES_LEAF: u32 = 1;
const DEADLINE_TIMER: u32 = 1 << 24;
const TOPOLOGY_LEAVES: [u32; 2] = [0xb, 0x1f];
const APIC_SHIFT: u32 = 24;
const RESERVED_FLAG: u64 = 2;

fn segment(selector: u16, kind: u8, is_code: bool) -> kvm_segment {
    kvm_segment {
        limit: u32::MAX,
        selector,
        type_: kind,
        present: 1,
        db: u8::from(!is_code),
        s: 1,
        l: u8::from(is_code),
        g: 1,
        ..Default::default()
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Beginning {
    pub(crate) tables: u64,
    pub(crate) entry: u64,
    pub(crate) stack: u64,
    pub(crate) boot: u64,
}

pub(crate) fn create(vm: &VmFd, number: u8, known: &CpuId, start: &Beginning) -> Result<VcpuFd> {
    let processor = vm
        .create_vcpu(number.into())
        .map_err(failed_to("make a processor"))?;
    let mut leaves = known.clone();
    for leaf in leaves.as_mut_slice() {
        if leaf.function == FEATURES_LEAF {
            leaf.ebx = leaf.ebx & !(0xff << APIC_SHIFT) | u32::from(number) << APIC_SHIFT;
            leaf.ecx |= DEADLINE_TIMER;
        } else if TOPOLOGY_LEAVES.contains(&leaf.function) {
            leaf.edx = number.into();
        }
    }
    processor
        .set_cpuid2(&leaves)
        .map_err(failed_to("describe a processor"))?;

    let mut system = processor
        .get_sregs()
        .map_err(failed_to("read a processor"))?;
    const EXECUTES_READS: u8 = 0xb;
    const READS_WRITES: u8 = 3;
    system.cs = segment(selector::KERNEL_CODE, EXECUTES_READS, true);
    let data = segment(selector::KERNEL_DATA, READS_WRITES, false);
    (system.ds, system.es, system.ss) = (data, data, data);
    (system.fs, system.gs) = (data, data);
    system.cr0 = PROTECTED
        | MONITORS_COPROCESSOR
        | EXTENSION_TYPE
        | NUMERIC_ERRORS
        | HONOURS_READ_ONLY
        | PAGED;
    system.cr3 = start.tables;
    system.cr4 = PHYSICAL_EXTENSION | GLOBAL_PAGES | SAVES_SSE | SSE_EXCEPTIONS;
    system.efer = SYSTEM_CALLS | LONG_MODE | NO_EXECUTE;
    processor
        .set_sregs(&system)
        .map_err(failed_to("set up a processor"))?;
    processor
        .set_regs(&kvm_regs {
            rip: start.entry,
            rsp: start.stack,
            rdi: start.boot,
            rsi: number.into(),
            rflags: RESERVED_FLAG,
            ..Default::default()
        })
        .map_err(failed_to("set up a processor"))?;
    if number != 0 {
        processor
            .set_mp_state(kvm_mp_state {
                mp_state: KVM_MP_STATE_RUNNABLE,
            })
            .map_err(failed_to("wake a processor"))?;
    }
    Ok(processor)
}
