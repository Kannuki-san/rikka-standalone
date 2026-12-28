use core::iter;
use core::ptr;
use core::slice;

use rikka_nt_executive::CodePage;

use super::text::{AnsiString, bytes_of, letters_of, order_bytes, take_letters};
use crate::driver::UnicodeString;
use crate::nls;
use crate::status::{BUFFER_OVERFLOW, NO_MEMORY, SUCCESS};

pub(super) trait Page {
    fn page() -> CodePage<'static>;
}

pub(super) struct Ansi;

impl Page for Ansi {
    fn page() -> CodePage<'static> {
        nls::ansi()
    }
}

pub(super) struct Oem;

impl Page for Oem {
    fn page() -> CodePage<'static> {
        nls::oem()
    }
}

fn capital(page: &CodePage<'_>, letter: u16) -> u16 {
    let mut widener = page.widener();
    let known = page.narrower().next(letter);
    let known = known.iter().find_map(|&byte| {
        let read = widener.next(byte);
        read.first().copied()
    });
    nls::upper(known.unwrap_or(letter))
}

fn narrow<P: Page, const RAISES: bool>(letters: &[u16], mut put: impl FnMut(&[u8]) -> bool) {
    let page = P::page();
    let mut narrower = page.narrower();
    for &letter in letters {
        let letter = if RAISES {
            capital(&page, letter)
        } else {
            letter
        };
        if !put(&narrower.next(letter)) {
            return;
        }
    }
    put(&narrower.finish());
}

fn widen<P: Page>(bytes: &[u8], mut put: impl FnMut(&[u16]) -> bool) {
    let mut widener = P::page().widener();
    for &byte in bytes {
        if !put(&widener.next(byte)) {
            return;
        }
    }
    put(&widener.finish());
}

struct Room<T> {
    to: *mut T,
    len: usize,
    written: usize,
    is_enough: bool,
}

impl<T: Copy> Room<T> {
    fn new(to: *mut T, len: usize) -> Self {
        Self {
            to,
            len,
            written: 0,
            is_enough: true,
        }
    }

    unsafe fn put(&mut self, letters: &[T]) -> bool {
        self.is_enough = self.len - self.written >= letters.len();
        if self.is_enough {
            let to = unsafe { self.to.add(self.written) };
            unsafe { ptr::copy_nonoverlapping(letters.as_ptr(), to, letters.len()) };
            self.written += letters.len();
        }
        self.is_enough
    }

    fn status(&self) -> u32 {
        if self.is_enough {
            SUCCESS
        } else {
            BUFFER_OVERFLOW
        }
    }
}

fn narrow_len<P: Page, const RAISES: bool>(letters: &[u16]) -> usize {
    let mut len = 0;
    narrow::<P, RAISES>(letters, |bytes| {
        len += bytes.len();
        true
    });
    len
}

fn wide_len<P: Page>(bytes: &[u8]) -> usize {
    let mut len = 0;
    widen::<P>(bytes, |letters| {
        len += letters.len();
        true
    });
    len
}

pub(super) unsafe extern "win64" fn to_narrow<P: Page, const RAISES: bool, const HAS_END: bool>(
    to: *mut AnsiString,
    from: *const UnicodeString,
    makes_room: u8,
) -> u32 {
    let end = usize::from(HAS_END);
    unsafe {
        let letters = letters_of(from);
        let given = if makes_room == 0 {
            to.read()
        } else {
            let needed = narrow_len::<P, RAISES>(letters) + end;
            let Some(made) = take_letters::<u8>(needed) else {
                return NO_MEMORY;
            };
            AnsiString {
                len: 0,
                room: needed as u16,
                letters: made.as_ptr(),
            }
        };
        let mut room = Room::new(given.letters, usize::from(given.room).saturating_sub(end));
        narrow::<P, RAISES>(letters, |bytes| room.put(bytes));
        if HAS_END && given.room != 0 {
            given.letters.add(room.written).write(0);
        }
        to.write(AnsiString {
            len: room.written as u16,
            ..given
        });
        room.status()
    }
}

pub(super) unsafe extern "win64" fn to_wide<P: Page, const HAS_END: bool>(
    to: *mut UnicodeString,
    from: *const AnsiString,
    makes_room: u8,
) -> u32 {
    unsafe {
        let bytes = bytes_of(from);
        let len = wide_len::<P>(bytes);
        let needed = (len + usize::from(HAS_END)) * 2;
        if makes_room != 0 {
            let Some(made) = take_letters::<u16>(needed / 2) else {
                return NO_MEMORY;
            };
            (*to).room = needed as u16;
            (*to).letters = made.as_ptr();
        } else if usize::from((*to).room) < len * 2 {
            return BUFFER_OVERFLOW;
        }
        let whole = usize::from((*to).room) / 2;
        let mut room = Room::new((*to).letters, whole);
        widen::<P>(bytes, |letters| room.put(letters));
        if room.written < whole {
            (*to).letters.add(room.written).write(0);
        }
        (*to).len = len as u16 * 2;
    }
    SUCCESS
}

unsafe fn tell_len(to: *mut u32, len: usize) {
    if let Some(to) = unsafe { to.as_mut() } {
        *to = len as u32;
    }
}

pub(super) unsafe extern "win64" fn narrow_all<P: Page, const RAISES: bool>(
    to: *mut u8,
    room: u32,
    written: *mut u32,
    from: *const u16,
    len: u32,
) -> u32 {
    unsafe {
        let letters = slice::from_raw_parts(from, len as usize / 2);
        let mut room = Room::new(to, room as usize);
        narrow::<P, RAISES>(letters, |bytes| room.put(bytes));
        tell_len(written, room.written);
        room.status()
    }
}

pub(super) unsafe extern "win64" fn widen_all<P: Page>(
    to: *mut u16,
    room: u32,
    written: *mut u32,
    from: *const u8,
    len: u32,
) -> u32 {
    unsafe {
        let bytes = slice::from_raw_parts(from, len as usize);
        let mut room = Room::new(to, room as usize / 2);
        widen::<P>(bytes, |letters| room.put(letters));
        tell_len(written, room.written * 2);
        room.status()
    }
}

pub(super) unsafe extern "win64" fn tell_narrow_len(
    to: *mut u32,
    from: *const u16,
    len: u32,
) -> u32 {
    unsafe {
        let letters = slice::from_raw_parts(from, len as usize / 2);
        to.write(narrow_len::<Ansi, false>(letters) as u32);
    }
    SUCCESS
}

pub(super) unsafe extern "win64" fn tell_wide_len(to: *mut u32, from: *const u8, len: u32) -> u32 {
    unsafe {
        let bytes = slice::from_raw_parts(from, len as usize);
        to.write(wide_len::<Ansi>(bytes) as u32 * 2);
    }
    SUCCESS
}

pub(super) unsafe extern "win64" fn narrow_size<P: Page>(text: *const UnicodeString) -> u32 {
    narrow_len::<P, false>(unsafe { letters_of(text) }) as u32 + 1
}

pub(super) unsafe extern "win64" fn wide_size<P: Page>(text: *const AnsiString) -> u32 {
    (wide_len::<P>(unsafe { bytes_of(text) }) as u32 + 1) * 2
}

pub(super) unsafe extern "win64" fn next_wide_letter(at: *mut *const u8) -> u16 {
    let mut widener = nls::ansi().widener();
    let next = || unsafe {
        let byte = (*at).read();
        *at = (*at).add(1);
        byte
    };
    let read = iter::repeat_with(|| widener.next(next())).find(|read| !read.is_empty());
    read.and_then(|read| read.first().copied()).unwrap_or(0)
}

pub(super) extern "win64" fn upper_byte(byte: u8) -> u8 {
    let page = nls::ansi();
    let read = page.widener().next(byte);
    let Some(&letter) = read.first() else {
        return byte;
    };
    match *page.narrower().next(nls::upper(letter)) {
        [raised] => raised,
        _ => byte,
    }
}

pub(super) unsafe extern "win64" fn raise_bytes(to: *mut AnsiString, from: *const AnsiString) {
    unsafe {
        let bytes = bytes_of(from);
        let len = bytes.len().min((*to).room.into());
        for (at, &byte) in bytes[..len].iter().enumerate() {
            (*to).letters.add(at).write(upper_byte(byte));
        }
        (*to).len = len as u16;
    }
}

pub(super) unsafe extern "win64" fn is_prefix(
    first: *const AnsiString,
    whole: *const AnsiString,
    folds: u8,
) -> u8 {
    unsafe {
        let (first, whole) = (bytes_of(first), bytes_of(whole));
        let start = whole.get(..first.len());
        start
            .is_some_and(|start| order_bytes(first, start, folds != 0) == 0)
            .into()
    }
}
