use core::ptr::{self, NonNull};
use core::slice;

use rikka_nt_executive::Tag;

use crate::driver::UnicodeString;
use crate::memory;

const TAG: Tag = Tag(u32::from_le_bytes(*b"Text"));
const LETTER_LEN: usize = size_of::<u16>();

pub(crate) struct Text(UnicodeString);

unsafe impl Send for Text {}

pub(crate) const fn is_separator(letter: u16) -> bool {
    letter == b'\\' as u16
}

impl Text {
    pub(crate) fn new(room: usize) -> Option<Self> {
        let len = (room + 1) * LETTER_LEN;
        let letters = memory::take(len, TAG)?.cast::<u16>().as_ptr();
        unsafe { letters.write(0) };
        Some(Self(UnicodeString {
            len: 0,
            room: len as u16,
            letters,
        }))
    }

    pub(crate) fn of(letters: &[u16]) -> Option<Self> {
        let mut made = Self::new(letters.len())?;
        made.add(letters);
        Some(made)
    }

    pub(crate) fn joined(parts: &[&[u16]]) -> Option<Self> {
        let mut made = Self::new(parts.iter().map(|part| part.len()).sum())?;
        parts.iter().for_each(|part| made.add(part));
        Some(made)
    }

    pub(crate) fn letters(&self) -> &[u16] {
        unsafe { letters_of(&self.0) }
    }

    pub(crate) fn as_unicode(&self) -> *const UnicodeString {
        &raw const self.0
    }

    pub(crate) fn add(&mut self, letters: &[u16]) {
        letters.iter().for_each(|&letter| self.push(letter));
    }

    pub(crate) fn add_plain(&mut self, text: &str) {
        text.encode_utf16().for_each(|letter| self.push(letter));
    }

    fn push(&mut self, letter: u16) {
        let at = usize::from(self.0.len) / LETTER_LEN;
        if (at + 2) * LETTER_LEN <= usize::from(self.0.room) {
            unsafe {
                self.0.letters.add(at).write(letter);
                self.0.letters.add(at + 1).write(0);
            }
            self.0.len += LETTER_LEN as u16;
        }
    }

    pub(crate) fn into_raw(self) -> UnicodeString {
        let raw = self.0;
        core::mem::forget(self);
        raw
    }

    pub(crate) fn is(&self, other: &[u16]) -> bool {
        let own = self.letters();
        let mut pairs = own.iter().zip(other);
        let same = |(&first, &second)| crate::nls::upper(first) == crate::nls::upper(second);
        own.len() == other.len() && pairs.all(same)
    }
}

impl core::fmt::Display for Text {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        self.0.fmt(formatter)
    }
}

impl Drop for Text {
    fn drop(&mut self) {
        if let Some(letters) = NonNull::new(self.0.letters) {
            unsafe { memory::give_back(letters.cast()) };
        }
    }
}

pub(crate) unsafe fn letters_of<'a>(text: *const UnicodeString) -> &'a [u16] {
    unsafe {
        match text.as_ref() {
            Some(text) if text.len != 0 => {
                slice::from_raw_parts(text.letters, usize::from(text.len) / LETTER_LEN)
            }
            _ => &[],
        }
    }
}

pub(crate) unsafe fn letters_until_end<'a>(text: *const u16) -> &'a [u16] {
    if ptr::eq(text, ptr::null()) {
        return &[];
    }
    unsafe {
        let mut len = 0;
        while text.add(len).read() != 0 {
            len += 1;
        }
        slice::from_raw_parts(text, len)
    }
}

const DIGITS: &[u8; 16] = b"0123456789abcdef";

pub(crate) fn hexadecimal<const LEN: usize>(value: u64) -> [u16; LEN] {
    core::array::from_fn(|at| {
        let shift = 4 * (LEN - 1 - at);
        DIGITS[(value >> shift & 0xf) as usize].into()
    })
}

pub(crate) const BRACED_LEN: usize = 38;

pub(crate) fn braced(id: &[u8; 16]) -> [u16; BRACED_LEN] {
    const ORDER: [usize; 16] = [3, 2, 1, 0, 5, 4, 7, 6, 8, 9, 10, 11, 12, 13, 14, 15];
    const DASHES: [usize; 4] = [9, 14, 19, 24];
    let mut text = [0; BRACED_LEN];
    text[0] = b'{'.into();
    text[BRACED_LEN - 1] = b'}'.into();
    let mut at = 1;
    for place in ORDER {
        if DASHES.contains(&at) {
            text[at] = b'-'.into();
            at += 1;
        }
        let [high, low] = hexadecimal::<2>(id[place].into());
        text[at] = high;
        text[at + 1] = low;
        at += 2;
    }
    text
}
