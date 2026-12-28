use core::arch::asm;
use core::mem::size_of;

use rikka_nt_ring0_abi::selector;

const DESCRIPTORS: usize = 12;
const STACK_LEN: usize = 0x4000;
const ALTERNATE_STACKS: usize = 4;

const PRESENT_CODE: u64 = 0x0020_9b00_0000_0000;
const PRESENT_DATA: u64 = 0x00cf_9300_0000_ffff;
const NARROW_CODE: u64 = 0x00cf_9b00_0000_ffff;
const OF_USER: u64 = 3 << 45;
const PRESENT_TASK: u64 = 0x89 << 40;

#[repr(C, packed(4))]
struct Task {
    reserved: u32,
    stacks: [u64; 3],
    unused: u64,
    alternates: [u64; 7],
    more_unused: u64,
    ports_at: u32,
}

#[repr(C, align(16))]
struct Stack([u8; STACK_LEN]);

#[repr(C)]
pub(crate) struct Segments {
    descriptors: [u64; DESCRIPTORS],
    task: Task,
    stacks: [Stack; ALTERNATE_STACKS],
}

#[repr(C, packed)]
pub(crate) struct TablePointer {
    pub(crate) limit: u16,
    pub(crate) base: u64,
}

fn task_descriptor(task: u64) -> [u64; 2] {
    let limit = size_of::<Task>() as u64 - 1;
    let low = limit | (task & 0xff_ffff) << 16 | (task >> 24 & 0xff) << 56 | PRESENT_TASK;
    [low, task >> 32]
}

impl Segments {
    pub(crate) fn descriptors(&self) -> u64 {
        self.descriptors.as_ptr() as u64
    }

    pub(crate) fn task(&self) -> u64 {
        (&raw const self.task) as u64
    }

    pub(crate) unsafe fn load(&mut self) {
        let mut alternates = [0; 7];
        for (to, stack) in alternates.iter_mut().zip(&self.stacks) {
            *to = (&raw const *stack) as u64 + STACK_LEN as u64;
        }
        self.task.alternates = alternates;
        self.task.ports_at = size_of::<Task>() as u32;
        let task = task_descriptor(self.task());
        let at = |selector: u16| usize::from(selector / 8);
        let entries = &mut self.descriptors;
        entries[at(selector::KERNEL_CODE)] = PRESENT_CODE;
        entries[at(selector::KERNEL_DATA)] = PRESENT_DATA;
        entries[at(selector::NARROW_USER_CODE)] = NARROW_CODE | OF_USER;
        entries[at(selector::USER_DATA)] = PRESENT_DATA | OF_USER;
        entries[at(selector::USER_CODE)] = PRESENT_CODE | OF_USER;
        entries[at(selector::TASK)..][..2].copy_from_slice(&task);
        let pointer = TablePointer {
            limit: size_of::<[u64; DESCRIPTORS]>() as u16 - 1,
            base: self.descriptors(),
        };
        unsafe {
            asm!(
                "lgdt [{pointer}]",
                "push {code}",
                "lea {next}, [rip + 2f]",
                "push {next}",
                "retfq",
                "2:",
                "mov ss, {data:x}",
                "mov ds, {data:x}",
                "mov es, {data:x}",
                "ltr {task:x}",
                pointer = in(reg) &raw const pointer,
                code = in(reg) u64::from(selector::KERNEL_CODE),
                next = out(reg) _,
                data = in(reg) u32::from(selector::KERNEL_DATA),
                task = in(reg) u32::from(selector::TASK),
            );
        }
    }
}
