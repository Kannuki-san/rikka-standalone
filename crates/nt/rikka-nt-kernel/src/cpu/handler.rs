use std::arch::naked_asm;
use std::io;
use std::mem::offset_of;

use rustix::mm::{MapFlags, ProtFlags, mmap_anonymous, munmap};

use super::block::{BLOCK_LEN, ThreadBlock};

const STACK_LEN: usize = 0x2_0000;

#[derive(Debug)]
pub(crate) struct AlternateStack(usize);

impl AlternateStack {
    pub(crate) fn install(block: usize) -> io::Result<Self> {
        const ROOM: usize = 2 * STACK_LEN;
        const FIRST: usize = 0x1000;
        let base = unsafe {
            let room = mmap_anonymous(
                std::ptr::null_mut(),
                ROOM,
                ProtFlags::READ | ProtFlags::WRITE,
                MapFlags::PRIVATE | MapFlags::NORESERVE,
            )? as usize;
            let base = room.next_multiple_of(STACK_LEN);
            let after = base + STACK_LEN;
            if base > room {
                munmap(room as *mut _, base - room)?;
            }
            if after < room + ROOM {
                munmap(after as *mut _, room + ROOM - after)?;
            }
            (base as *mut usize).write(block);
            base
        };
        let stack = libc::stack_t {
            ss_sp: (base + FIRST) as *mut _,
            ss_flags: 0,
            ss_size: STACK_LEN - FIRST,
        };
        let made = Self(base);
        if unsafe { libc::sigaltstack(&stack, std::ptr::null_mut()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(made)
    }
}

impl Drop for AlternateStack {
    fn drop(&mut self) {
        let disabled = libc::stack_t {
            ss_sp: std::ptr::null_mut(),
            ss_flags: libc::SS_DISABLE,
            ss_size: 0,
        };
        unsafe {
            libc::sigaltstack(&disabled, std::ptr::null_mut());
            let _ = munmap(self.0 as *mut _, STACK_LEN);
        }
    }
}

macro_rules! handler {
    ($name:ident, $handles:path) => {
        #[unsafe(naked)]
        pub(super) unsafe extern "C" fn $name(
            _signal: libc::c_int,
            _information: *mut libc::siginfo_t,
            _context: *mut libc::c_void,
        ) {
            naked_asm!(
                "rdfsbase rax",
                "shr rax, 32",
                "jz 2f",
                "jmp {handle}",
                "2:",
                "mov rcx, rsp",
                "and rcx, {stack_mask}",
                "mov rcx, [rcx]",
                "mov r8, [rcx + {kernel_base}]",
                "wrfsbase r8",
                "rdgsbase r9",
                "lea r8, [rcx + {block_len}]",
                "cmp r8, r9",
                "jne 3f",
                "push rbx",
                "mov rbx, rcx",
                "call {handle}",
                "mov rax, [rbx + {user_base}]",
                "wrfsbase rax",
                "pop rbx",
                "ret",
                "3:",
                "wrgsbase r8",
                "mov r8, [rcx + {user_base}]",
                "wrfsbase r8",
                "ret",
                handle = sym $handles,
                stack_mask = const -(STACK_LEN as i32),
                block_len = const BLOCK_LEN,
                kernel_base = const offset_of!(ThreadBlock, kernel_base),
                user_base = const offset_of!(ThreadBlock, user_base),
            )
        }
    };
}

handler!(on_fault, super::faults::on_fault);
handler!(on_request, super::interrupt::on_request);
