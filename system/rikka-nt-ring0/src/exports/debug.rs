use core::arch::naked_asm;
use core::fmt::Write;

use rikka_nt_executive::{Unit, format};

use crate::log::Line;
use crate::nls;

unsafe fn write(text: *const u8, arguments: *const u64) {
    let mut line = Line::new();
    let mut widener = nls::ansi().widener();
    let mut write_letter = |letter: u16| {
        let letter = char::from_u32(letter.into()).unwrap_or(char::REPLACEMENT_CHARACTER);
        if letter != '\r' && letter != '\n' {
            let _ = line.write_char(letter);
        }
    };
    let mut write = |unit: Unit| match unit {
        Unit::Byte(byte) => widener
            .next(byte)
            .iter()
            .copied()
            .for_each(&mut write_letter),
        Unit::Wide(letter) => write_letter(letter),
    };
    unsafe { format(text, arguments, &mut write) };
    line.send();
}

unsafe extern "win64" fn write_all(arguments: *const u64) -> u32 {
    unsafe { write(arguments.read() as *const u8, arguments.add(1)) };
    0
}

unsafe extern "win64" fn write_with_level(arguments: *const u64) -> u32 {
    unsafe { write(arguments.add(2).read() as *const u8, arguments.add(3)) };
    0
}

macro_rules! variadic {
    ($name:ident => $to:ident) => {
        #[unsafe(naked)]
        pub(super) unsafe extern "win64" fn $name() -> u32 {
            naked_asm!(
                "mov [rsp + 8], rcx",
                "mov [rsp + 16], rdx",
                "mov [rsp + 24], r8",
                "mov [rsp + 32], r9",
                "lea rcx, [rsp + 8]",
                "sub rsp, 40",
                "call {to}",
                "add rsp, 40",
                "ret",
                to = sym $to,
            )
        }
    };
}

variadic!(print => write_all);
variadic!(print_with_level => write_with_level);

pub(super) unsafe extern "win64" fn print_list_with_level(
    _component: u32,
    _level: u32,
    text: *const u8,
    arguments: *const u64,
) -> u32 {
    unsafe { write(text, arguments) };
    0
}

pub(super) unsafe extern "win64" fn print_list_with_prefix(
    _prefix: *const u8,
    _component: u32,
    _level: u32,
    text: *const u8,
    arguments: *const u64,
) -> u32 {
    unsafe { write(text, arguments) };
    0
}
