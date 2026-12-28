use std::arch::asm;
use std::io;

const ENTRY: u32 = 12;
const SELECTOR: u16 = (ENTRY as u16) << 3 | 3;

#[repr(C)]
struct Descriptor {
    entry: u32,
    base: u32,
    limit: u32,
    flags: u32,
}

pub(super) fn base() -> u64 {
    let base;
    unsafe { asm!("rdfsbase {}", out(reg) base, options(nomem, nostack, preserves_flags)) };
    base
}

pub(super) fn load(narrow: u64, room: usize) -> io::Result<()> {
    const SET_THREAD_AREA: u32 = 243;
    const WHOLE: u32 = 0xf_ffff;
    const FLAGS: u32 = 1 | 1 << 4 | 1 << 6;
    let descriptor = room.next_multiple_of(align_of::<Descriptor>()) as *mut Descriptor;
    unsafe {
        descriptor.write(Descriptor {
            entry: ENTRY,
            base: narrow as u32,
            limit: WHOLE,
            flags: FLAGS,
        });
    }
    let result: i32;
    unsafe {
        asm!(
            "xchg {room}, rbx",
            "int 0x80",
            "xchg {room}, rbx",
            room = inout(reg) descriptor => _,
            inlateout("eax") SET_THREAD_AREA => result,
            out("r8") _,
            out("r9") _,
            out("r10") _,
            out("r11") _,
        );
    }
    if result != 0 {
        return Err(io::Error::from_raw_os_error(-result));
    }
    unsafe {
        asm!(
            "rdfsbase {base}",
            "mov fs, {selector:x}",
            "wrfsbase {base}",
            base = out(reg) _,
            selector = in(reg) SELECTOR,
            options(nostack, preserves_flags),
        );
    }
    Ok(())
}
