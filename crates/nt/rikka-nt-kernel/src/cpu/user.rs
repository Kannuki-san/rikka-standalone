use std::arch::global_asm;
use std::fmt;
use std::marker::PhantomData;
use std::mem::MaybeUninit;

use rikka_nt_abi::{NtStatus, Plain};

global_asm!(
    ".pushsection .text.rikka_nt_user_copy, \"ax\", @progbits",
    ".balign 16",
    ".hidden rikka_nt_user_copy",
    ".globl rikka_nt_user_copy",
    "rikka_nt_user_copy:",
    ".hidden rikka_nt_user_copy_start",
    ".globl rikka_nt_user_copy_start",
    "rikka_nt_user_copy_start:",
    "cmp rdx, 256",
    "ja 4f",
    "sub rdx, 8",
    "jb 3f",
    "2:",
    "mov rax, [rsi]",
    "mov [rdi], rax",
    "add rsi, 8",
    "add rdi, 8",
    "sub rdx, 8",
    "jae 2b",
    "3:",
    "add rdx, 8",
    "jz 5f",
    "test dl, 4",
    "jz 6f",
    "mov eax, [rsi]",
    "mov [rdi], eax",
    "add rsi, 4",
    "add rdi, 4",
    "6:",
    "test dl, 2",
    "jz 7f",
    "movzx eax, word ptr [rsi]",
    "mov [rdi], ax",
    "add rsi, 2",
    "add rdi, 2",
    "7:",
    "test dl, 1",
    "jz 5f",
    "movzx eax, byte ptr [rsi]",
    "mov [rdi], al",
    "jmp 5f",
    "4:",
    "mov rcx, rdx",
    "rep movsb",
    "5:",
    "jmp 8f",
    ".hidden rikka_nt_user_add",
    ".globl rikka_nt_user_add",
    "rikka_nt_user_add:",
    "lock add dword ptr [rdi], esi",
    "8:",
    ".hidden rikka_nt_user_copy_end",
    ".globl rikka_nt_user_copy_end",
    "rikka_nt_user_copy_end:",
    "xor eax, eax",
    "ret",
    ".hidden rikka_nt_user_copy_failed",
    ".globl rikka_nt_user_copy_failed",
    "rikka_nt_user_copy_failed:",
    "mov eax, 1",
    "ret",
    ".popsection",
);

unsafe extern "sysv64" {
    fn rikka_nt_user_copy(to: *mut u8, from: *const u8, len: usize) -> u32;
    fn rikka_nt_user_add(to: *mut u32, amount: u32) -> u32;
    fn rikka_nt_user_copy_start();
    fn rikka_nt_user_copy_end();
    fn rikka_nt_user_copy_failed();
}

pub(super) fn landing_for(rip: u64) -> Option<u64> {
    let start = rikka_nt_user_copy_start as *const () as u64;
    let end = rikka_nt_user_copy_end as *const () as u64;
    (start..end)
        .contains(&rip)
        .then_some(rikka_nt_user_copy_failed as *const () as u64)
}

/// Copies from user memory, which may not be there.
pub fn copy_in(address: u64, to: &mut [u8]) -> Result<(), NtStatus> {
    let failed = unsafe { rikka_nt_user_copy(to.as_mut_ptr(), address as *const u8, to.len()) };
    if failed == 0 {
        Ok(())
    } else {
        Err(NtStatus::ACCESS_VIOLATION)
    }
}

/// Copies to user memory, which may not be there or writable.
pub fn copy_out(address: u64, from: &[u8]) -> Result<(), NtStatus> {
    let failed = unsafe { rikka_nt_user_copy(address as *mut u8, from.as_ptr(), from.len()) };
    if failed == 0 {
        Ok(())
    } else {
        Err(NtStatus::ACCESS_VIOLATION)
    }
}

pub(crate) fn add_to(number: User<u32>, amount: u32) -> Result<(), NtStatus> {
    let failed = unsafe { rikka_nt_user_add(number.address as *mut u32, amount) };
    if failed == 0 {
        Ok(())
    } else {
        Err(NtStatus::ACCESS_VIOLATION)
    }
}

/// An address user mode passed, not trusted to be readable or writable.
pub struct User<T> {
    address: u64,
    target: PhantomData<fn() -> T>,
}

impl<T> Clone for User<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for User<T> {}

impl<T> fmt::Debug for User<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{:#x}", self.address)
    }
}

impl<T> User<T> {
    pub fn new(address: u64) -> Self {
        Self {
            address,
            target: PhantomData,
        }
    }

    pub fn address(self) -> u64 {
        self.address
    }

    pub fn is_null(self) -> bool {
        self.address == 0
    }

    pub fn cast<U>(self) -> User<U> {
        User::new(self.address)
    }

    pub fn byte_offset(self, offset: usize) -> Self {
        Self::new(self.address.wrapping_add(offset as u64))
    }

    /// The pointer, unless it is null.
    pub fn given(self) -> Option<Self> {
        (!self.is_null()).then_some(self)
    }
}

impl User<u16> {
    /// Reads a text up to the zero behind it.
    pub fn read_text(self) -> Result<String, NtStatus> {
        const MOST_UNITS: usize = 1 << 16;
        let units = (0..MOST_UNITS)
            .map(|index| self.at(index).read())
            .take_while(|unit| *unit != Ok(0))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(String::from_utf16_lossy(&units))
    }
}

impl<T: Plain> User<T> {
    pub fn read(self) -> Result<T, NtStatus> {
        let mut value = MaybeUninit::<T>::zeroed();
        let bytes = unsafe {
            std::slice::from_raw_parts_mut(value.as_mut_ptr().cast::<u8>(), size_of::<T>())
        };
        copy_in(self.address, bytes)?;
        Ok(unsafe { value.assume_init() })
    }

    pub fn write(self, value: T) -> Result<(), NtStatus> {
        self.write_all(std::slice::from_ref(&value))
    }

    pub fn at(self, index: usize) -> Self {
        self.byte_offset(index * size_of::<T>())
    }

    pub fn read_all(self, count: usize) -> Result<Vec<T>, NtStatus> {
        let mut values: Vec<T> = Vec::with_capacity(count);
        let bytes = unsafe {
            std::ptr::write_bytes(values.as_mut_ptr(), 0, count);
            std::slice::from_raw_parts_mut(values.as_mut_ptr().cast::<u8>(), count * size_of::<T>())
        };
        copy_in(self.address, bytes)?;
        unsafe { values.set_len(count) };
        Ok(values)
    }

    pub fn write_all(self, values: &[T]) -> Result<(), NtStatus> {
        let bytes = unsafe {
            std::slice::from_raw_parts(values.as_ptr().cast::<u8>(), size_of_val(values))
        };
        copy_out(self.address, bytes)
    }
}
