use std::io;

use crate::gate::{ACTION_GATE, STACK_GATE};
use crate::mapping::{Mapped, PAGE};

const REDIRECTED: [(libc::c_long, u32); 2] = [
    (libc::SYS_rt_sigaction, ACTION_GATE),
    (libc::SYS_sigaltstack, STACK_GATE),
];
const OWN_PROGRAM: &[u8] = b"\0/proc/self/exe\0";
const DISPLACEMENT_LEN: usize = 4;

pub(crate) fn redirect_signals(mapped: &Mapped) -> io::Result<()> {
    REDIRECTED.into_iter().try_for_each(|(number, gate)| {
        let mut call = [0xb8, 0, 0, 0, 0, 0x0f, 0x05];
        call[1..5].copy_from_slice(&(number as u32).to_le_bytes());
        let places = places(mapped, true, |_, bytes| bytes.starts_with(&call));
        let &[place] = places.as_slice() else {
            return Err(io::Error::other("signals are set up in an unknown way"));
        };
        let mut code = [0xff, 0x14, 0x25, 0, 0, 0, 0];
        code[3..].copy_from_slice(&gate.to_le_bytes());
        overwrite(place, &code)
    })
}

pub(crate) fn name_program(linker: &Mapped, path: &[u8]) -> io::Result<()> {
    let own = places(linker, false, |_, bytes| bytes.starts_with(OWN_PROGRAM));
    let &[own] = own.as_slice() else {
        return Err(io::Error::other(
            "dynamic linker asks for its program in an unknown way",
        ));
    };
    let room = linker.spare_page();
    if path.len() >= PAGE as usize {
        return Err(io::Error::from(io::ErrorKind::InvalidFilename));
    }
    overwrite(room, path)?;
    let refers = |address: u64, bytes: &[u8]| {
        let displacement = bytes.first_chunk().copied().map(i32::from_le_bytes);
        let end = address + DISPLACEMENT_LEN as u64;
        displacement.is_some_and(|by| end.wrapping_add_signed(by.into()) == own + 1)
    };
    let references = places(linker, true, refers);
    if references.is_empty() {
        return Err(io::Error::other(
            "dynamic linker never asks for its program",
        ));
    }
    for place in references {
        let by = room.wrapping_sub(place + DISPLACEMENT_LEN as u64) as i32;
        overwrite(place, &by.to_le_bytes())?;
    }
    Ok(())
}

fn places(mapped: &Mapped, is_code: bool, is_wanted: impl Fn(u64, &[u8]) -> bool) -> Vec<u64> {
    let segments = mapped.image.segments.iter();
    segments
        .filter(|segment| segment.is_executable == is_code && !segment.is_writable)
        .flat_map(|segment| {
            let start = mapped.base + segment.address;
            let len = segment.file_len as usize;
            let bytes = unsafe { std::slice::from_raw_parts(start as *const u8, len) };
            let is_wanted = &is_wanted;
            (0..len)
                .map(move |at| (start + at as u64, &bytes[at..]))
                .filter(move |(address, rest)| is_wanted(*address, rest))
                .map(|(address, _)| address)
        })
        .collect()
}

pub(crate) fn overwrite(place: u64, bytes: &[u8]) -> io::Result<()> {
    let start = place & !(PAGE - 1);
    let len = (place + bytes.len() as u64 - start).next_multiple_of(PAGE) as usize;
    let protect = |protection| match unsafe { libc::mprotect(start as *mut _, len, protection) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    };
    protect(libc::PROT_READ | libc::PROT_WRITE)?;
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), place as *mut u8, bytes.len()) };
    protect(libc::PROT_READ | libc::PROT_EXEC)
}
