use core::arch::naked_asm;
use core::fmt::{self, Write};
use core::slice;
use core::str;

use crate::log;
use crate::panic::stop;
use crate::thread::Thread;

const ENTRY_POINT_NOT_FOUND: u64 = 0xc000_0139;
pub(crate) const DEPTH: usize = 48;

#[repr(C)]
pub(crate) struct Record {
    target: u64,
    name: *const u8,
    name_len: usize,
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(crate) struct Return {
    address: u64,
    record: *const u8,
}

struct Text(*const u16);

impl fmt::Display for Text {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        const MOST_UNITS: usize = 80;
        if self.0.is_null() {
            return formatter.write_str("none");
        }
        let units = (0..MOST_UNITS).map(|index| unsafe { self.0.add(index).read_unaligned() });
        char::decode_utf16(units.take_while(|unit| *unit != 0))
            .try_for_each(|unit| formatter.write_char(unit.unwrap_or(char::REPLACEMENT_CHARACTER)))
    }
}

impl Record {
    fn log_texts(&self, first: u64, second: u64) {
        let thread = unsafe { (*Thread::current()).client.thread };
        let [first, second] = [first, second].map(|text| Text(text as *const u16));
        match self.name() {
            "wcslen" | "wcsnlen" | "wcschr" | "wcsrchr" => log!("{thread}   \"{first}\""),
            "RtlInitUnicodeString" | "RtlInitUnicodeStringEx" => log!("{thread}   \"{second}\""),
            "wcsstr" | "wcscmp" | "wcsncmp" | "_wcsicmp" | "_wcsnicmp" => {
                log!("{thread}   \"{first}\", \"{second}\"");
            }
            _ => {}
        }
    }

    fn name(&self) -> &str {
        unsafe { str::from_utf8_unchecked(slice::from_raw_parts(self.name, self.name_len)) }
    }

    fn may_return_elsewhere(&self) -> bool {
        const PARTS: [&str; 8] = [
            "Raise",
            "Unwind",
            "Capture",
            "handler",
            "Exception",
            "Probe",
            "Terminate",
            "Bug",
        ];
        PARTS.iter().any(|part| self.name().contains(part))
    }
}

unsafe extern "win64" fn note_call(record: *const Record, arguments: *const u64, back: *mut u64) {
    unsafe {
        let record = &*record;
        let [first, second, third, fourth] = arguments.cast::<[u64; 4]>().read();
        let from = back.read();
        let thread = Thread::current();
        log!(
            "{} {}({first:#x}, {second:#x}, {third:#x}, {fourth:#x}) from {from:#x}",
            (*thread).client.thread,
            record.name(),
        );
        record.log_texts(first, second);
        if record.may_return_elsewhere() {
            return;
        }
        let returns = &mut (*thread).returns;
        let depth = &mut (*thread).return_count;
        if *depth < DEPTH {
            returns[*depth] = Return {
                address: from,
                record: (&raw const *record).cast(),
            };
            *depth += 1;
            back.write(note_return as *const () as u64);
        }
    }
}

unsafe extern "win64" fn leave(result: u64) -> u64 {
    unsafe {
        let thread = Thread::current();
        let depth = &mut (*thread).return_count;
        *depth -= 1;
        let returns = &(*thread).returns;
        let Return { address, record } = returns[*depth];
        let record = &*record.cast::<Record>();
        log!(
            "{}   {} -> {result:#x}",
            (*thread).client.thread,
            record.name()
        );
        address
    }
}

#[unsafe(naked)]
unsafe extern "C" fn note_return() {
    naked_asm!(
        "push rax",
        "push rax",
        "sub rsp, 48",
        "movups [rsp + 32], xmm0",
        "mov rcx, rax",
        "call {leave}",
        "movups xmm0, [rsp + 32]",
        "add rsp, 48",
        "mov [rsp + 8], rax",
        "pop rax",
        "ret",
        leave = sym leave,
    )
}

#[unsafe(naked)]
pub(crate) unsafe extern "C" fn enter() {
    naked_asm!(
        "mov [rsp + 8], rcx",
        "mov [rsp + 16], rdx",
        "mov [rsp + 24], r8",
        "mov [rsp + 32], r9",
        "push r11",
        "sub rsp, 96",
        "movups [rsp + 32], xmm0",
        "movups [rsp + 48], xmm1",
        "movups [rsp + 64], xmm2",
        "movups [rsp + 80], xmm3",
        "mov rcx, r11",
        "lea rdx, [rsp + 112]",
        "lea r8, [rsp + 104]",
        "call {note}",
        "movups xmm0, [rsp + 32]",
        "movups xmm1, [rsp + 48]",
        "movups xmm2, [rsp + 64]",
        "movups xmm3, [rsp + 80]",
        "add rsp, 96",
        "pop r11",
        "mov rcx, [rsp + 8]",
        "mov rdx, [rsp + 16]",
        "mov r8, [rsp + 24]",
        "mov r9, [rsp + 32]",
        "jmp [r11]",
        note = sym note_call,
    )
}

unsafe extern "C" fn report_missing(record: *const Record, from: u64) -> ! {
    let record = unsafe { &*record };
    log!("{} is not there, called from {from:#x}", record.name());
    stop(ENTRY_POINT_NOT_FOUND, [record.name as u64, from, 0, 0]);
}

#[unsafe(naked)]
pub(crate) unsafe extern "C" fn missing() -> ! {
    naked_asm!(
        "mov rdi, r11",
        "mov rsi, [rsp]",
        "and rsp, -16",
        "call {report}",
        report = sym report_missing,
    )
}
