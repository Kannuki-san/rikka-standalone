use core::cmp::Ordering;
use core::fmt::Write;
use core::ptr::{self, NonNull};

use rikka_nt_executive::Tag;

use super::letters::upper_byte;
use crate::driver::UnicodeString;
use crate::memory;
use crate::nls::{lower, upper};
use crate::status::{BUFFER_OVERFLOW, BUFFER_TOO_SMALL, INVALID_PARAMETER, NO_MEMORY, SUCCESS};
pub(super) use crate::text::letters_of;

const TAG: Tag = Tag(u32::from_le_bytes(*b"Strg"));

#[derive(Clone, Copy)]
#[repr(C)]
pub(super) struct AnsiString {
    pub(super) len: u16,
    pub(super) room: u16,
    pub(super) letters: *mut u8,
}

pub(super) trait Unit: Copy + Eq {
    const ZERO: Self;

    fn code(self) -> u16;

    fn folded(self) -> u16 {
        upper(self.code())
    }
}

impl Unit for u8 {
    const ZERO: Self = 0;

    fn code(self) -> u16 {
        self.into()
    }
}

impl Unit for u16 {
    const ZERO: Self = 0;

    fn code(self) -> u16 {
        self
    }
}

unsafe fn len_of<T: Unit>(text: *const T, most: usize) -> usize {
    (0..most)
        .find(|&at| unsafe { text.add(at).read() } == T::ZERO)
        .unwrap_or(most)
}

unsafe fn compare<T: Unit>(first: *const T, second: *const T, most: usize, folds: bool) -> i32 {
    for at in 0..most {
        let (one, other) = unsafe { (first.add(at).read(), second.add(at).read()) };
        let (left, right) = if folds {
            (one.folded(), other.folded())
        } else {
            (one.code(), other.code())
        };
        match left.cmp(&right) {
            Ordering::Less => return -1,
            Ordering::Greater => return 1,
            Ordering::Equal if one == T::ZERO => return 0,
            Ordering::Equal => {}
        }
    }
    0
}

pub(super) unsafe extern "win64" fn compare_all<T: Unit>(first: *const T, second: *const T) -> i32 {
    unsafe { compare(first, second, usize::MAX, false) }
}

pub(super) unsafe extern "win64" fn compare_some<T: Unit>(
    first: *const T,
    second: *const T,
    most: usize,
) -> i32 {
    unsafe { compare(first, second, most, false) }
}

pub(super) unsafe extern "win64" fn compare_all_folded<T: Unit>(
    first: *const T,
    second: *const T,
) -> i32 {
    unsafe { compare(first, second, usize::MAX, true) }
}

pub(super) unsafe extern "win64" fn compare_some_folded<T: Unit>(
    first: *const T,
    second: *const T,
    most: usize,
) -> i32 {
    unsafe { compare(first, second, most, true) }
}

pub(super) unsafe extern "win64" fn find_letter<T: Unit>(text: *const T, letter: u32) -> *const T {
    let mut at = text;
    loop {
        let found = unsafe { at.read() };
        if found.code() == letter as u16 {
            return at;
        }
        if found == T::ZERO {
            return ptr::null();
        }
        at = unsafe { at.add(1) };
    }
}

pub(super) unsafe extern "win64" fn find_last_letter<T: Unit>(
    text: *const T,
    letter: u32,
) -> *const T {
    unsafe {
        let len = len_of(text, usize::MAX);
        let found = (0..=len)
            .rev()
            .find(|&at| text.add(at).read().code() == letter as u16);
        found.map_or(ptr::null(), |at| text.add(at))
    }
}

pub(super) unsafe extern "win64" fn len_within<T: Unit>(text: *const T, most: usize) -> usize {
    unsafe { len_of(text, most) }
}

pub(super) unsafe extern "win64" fn whole_len<T: Unit>(text: *const T) -> usize {
    unsafe { len_of(text, usize::MAX) }
}

pub(super) unsafe extern "win64" fn begin_unicode(to: *mut UnicodeString, text: *mut u16) {
    const MOST_LETTERS: usize = 0x7ffe;
    let len = if text.is_null() {
        0
    } else {
        unsafe { len_of(text, MOST_LETTERS) }
    } as u16
        * 2;
    let room = if text.is_null() { 0 } else { len + 2 };
    unsafe {
        to.write(UnicodeString {
            len,
            room,
            letters: text,
        });
    }
}

pub(super) unsafe extern "win64" fn begin_ansi(to: *mut AnsiString, text: *mut u8) {
    const MOST_LETTERS: usize = 0xfffe;
    let len = if text.is_null() {
        0
    } else {
        unsafe { len_of(text, MOST_LETTERS) }
    } as u16;
    let room = if text.is_null() { 0 } else { len + 1 };
    unsafe {
        to.write(AnsiString {
            len,
            room,
            letters: text,
        });
    }
}

unsafe fn put_after(to: *mut UnicodeString, start: u16, letters: &[u16]) -> bool {
    unsafe {
        let room = usize::from(((*to).room - start) / 2);
        let count = letters.len().min(room);
        let place = (*to).letters.add(usize::from(start / 2));
        ptr::copy(letters.as_ptr(), place, count);
        (*to).len = start + count as u16 * 2;
        if count < room {
            place.add(count).write(0);
        }
        count == letters.len()
    }
}

pub(super) unsafe extern "win64" fn copy(to: *mut UnicodeString, from: *const UnicodeString) {
    unsafe {
        if from.is_null() {
            (*to).len = 0;
        } else {
            put_after(to, 0, letters_of(from));
        }
    }
}

unsafe fn append_letters(to: *mut UnicodeString, letters: &[u16]) -> u32 {
    unsafe {
        let len = usize::from((*to).len) + letters.len() * 2;
        if len > usize::from((*to).room) {
            return BUFFER_TOO_SMALL;
        }
        put_after(to, (*to).len, letters);
    }
    SUCCESS
}

pub(super) unsafe extern "win64" fn append(
    to: *mut UnicodeString,
    from: *const UnicodeString,
) -> u32 {
    unsafe { append_letters(to, letters_of(from)) }
}

pub(super) unsafe extern "win64" fn append_text(to: *mut UnicodeString, from: *const u16) -> u32 {
    if from.is_null() {
        return SUCCESS;
    }
    unsafe {
        let len = len_of(from, usize::MAX);
        append_letters(to, core::slice::from_raw_parts(from, len))
    }
}

fn order_by<T: Copy, U: Into<i32>>(first: &[T], second: &[T], change: impl Fn(T) -> U) -> i32 {
    let mut pairs = first.iter().zip(second);
    let difference = pairs.find_map(|(&one, &other)| {
        let difference = change(one).into() - change(other).into();
        (difference != 0).then_some(difference)
    });
    difference.unwrap_or(first.len() as i32 - second.len() as i32)
}

fn order(first: &[u16], second: &[u16], folds: bool) -> i32 {
    order_by(
        first,
        second,
        |letter| {
            if folds { upper(letter) } else { letter }
        },
    )
}

pub(super) unsafe extern "win64" fn compare_unicode(
    first: *const UnicodeString,
    second: *const UnicodeString,
    folds: u8,
) -> i32 {
    unsafe { order(letters_of(first), letters_of(second), folds != 0) }
}

pub(super) unsafe extern "win64" fn equals_unicode(
    first: *const UnicodeString,
    second: *const UnicodeString,
    folds: u8,
) -> u8 {
    u8::from(unsafe { compare_unicode(first, second, folds) } == 0)
}

pub(super) unsafe extern "win64" fn is_prefix(
    prefix: *const UnicodeString,
    text: *const UnicodeString,
    folds: u8,
) -> u8 {
    let (prefix, text) = unsafe { (letters_of(prefix), letters_of(text)) };
    let start = text.get(..prefix.len());
    start
        .is_some_and(|start| order(prefix, start, folds != 0) == 0)
        .into()
}

pub(super) fn take_letters<T>(count: usize) -> Option<NonNull<T>> {
    memory::take(count * size_of::<T>(), TAG).map(NonNull::cast)
}

unsafe fn give_back<T>(letters: *mut T) {
    if let Some(letters) = NonNull::new(letters) {
        unsafe { memory::give_back(letters.cast()) };
    }
}

pub(super) unsafe extern "win64" fn free_unicode(text: *mut UnicodeString) {
    unsafe {
        give_back((*text).letters);
        text.write(UnicodeString::EMPTY);
    }
}

pub(super) unsafe extern "win64" fn free_ansi(text: *mut AnsiString) {
    unsafe {
        give_back((*text).letters);
        text.write(AnsiString {
            len: 0,
            room: 0,
            letters: ptr::null_mut(),
        });
    }
}

pub(super) unsafe extern "win64" fn duplicate(
    flags: u32,
    from: *const UnicodeString,
    to: *mut UnicodeString,
) -> u32 {
    const ENDS_WITH_ZERO: u32 = 1;
    const EVEN_WHEN_EMPTY: u32 = 2;
    let ends = flags & ENDS_WITH_ZERO != 0;
    unsafe {
        let letters = letters_of(from);
        let is_needed = !letters.is_empty() || ends && flags & EVEN_WHEN_EMPTY != 0;
        let count = letters.len() + usize::from(ends);
        let made = if is_needed {
            let Some(made) = take_letters::<u16>(count) else {
                return NO_MEMORY;
            };
            made.as_ptr()
        } else {
            ptr::null_mut()
        };
        to.write(UnicodeString {
            len: 0,
            room: if is_needed { count as u16 * 2 } else { 0 },
            letters: made,
        });
        if is_needed {
            put_after(to, 0, letters);
        }
    }
    SUCCESS
}

pub(super) unsafe extern "win64" fn write_number(
    value: u32,
    base: u32,
    to: *mut UnicodeString,
) -> u32 {
    const MOST_DIGITS: usize = 32;
    let base = match base {
        0 => 10,
        2 | 8 | 10 | 16 => base,
        _ => return INVALID_PARAMETER,
    };
    let mut digits = [0_u16; MOST_DIGITS];
    let mut from = MOST_DIGITS;
    let mut rest = value;
    while rest != 0 || from == MOST_DIGITS {
        from -= 1;
        let digit = char::from_digit(rest % base, base).unwrap_or('?');
        digits[from] = digit.to_ascii_uppercase() as u16;
        rest /= base;
    }
    let digits = &digits[from..];
    unsafe {
        if usize::from((*to).room) < digits.len() * 2 {
            return BUFFER_OVERFLOW;
        }
        put_after(to, 0, digits);
    }
    SUCCESS
}

#[repr(C)]
pub(super) struct Guid {
    first: u32,
    second: u16,
    third: u16,
    rest: [u8; 8],
}

struct Letters {
    at: *mut u16,
}

impl Write for Letters {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        for letter in text.encode_utf16() {
            unsafe {
                self.at.write(letter);
                self.at = self.at.add(1);
            }
        }
        Ok(())
    }
}

pub(super) unsafe extern "win64" fn write_guid(guid: *const Guid, to: *mut UnicodeString) -> u32 {
    const LETTERS: usize = 38;
    let Some(made) = take_letters::<u16>(LETTERS + 1) else {
        return NO_MEMORY;
    };
    unsafe {
        let Guid {
            first,
            second,
            third,
            rest: [a, b, c, d, e, f, g, h],
        } = guid.read();
        let mut letters = Letters { at: made.as_ptr() };
        let _ = write!(
            letters,
            "{{{first:08X}-{second:04X}-{third:04X}-{a:02X}{b:02X}-\
             {c:02X}{d:02X}{e:02X}{f:02X}{g:02X}{h:02X}}}\0"
        );
        to.write(UnicodeString {
            len: LETTERS as u16 * 2,
            room: (LETTERS as u16 + 1) * 2,
            letters: made.as_ptr(),
        });
    }
    SUCCESS
}

pub(super) unsafe fn bytes_of<'a>(text: *const AnsiString) -> &'a [u8] {
    unsafe {
        let len = usize::from((*text).len);
        if (*text).letters.is_null() {
            return &[];
        }
        core::slice::from_raw_parts((*text).letters, len)
    }
}

pub(super) fn order_bytes(first: &[u8], second: &[u8], folds: bool) -> i32 {
    order_by(first, second, |letter| {
        if folds { upper_byte(letter) } else { letter }
    })
}

pub(super) unsafe extern "win64" fn compare_ansi(
    first: *const AnsiString,
    second: *const AnsiString,
    folds: u8,
) -> i32 {
    unsafe { order_bytes(bytes_of(first), bytes_of(second), folds != 0) }
}

pub(super) unsafe extern "win64" fn equals_ansi(
    first: *const AnsiString,
    second: *const AnsiString,
    folds: u8,
) -> u8 {
    (unsafe { compare_ansi(first, second, folds) } == 0).into()
}

pub(super) unsafe extern "win64" fn compare_letters(
    first: *const u16,
    first_len: usize,
    second: *const u16,
    second_len: usize,
    folds: u8,
) -> i32 {
    unsafe {
        let first = core::slice::from_raw_parts(first, first_len);
        let second = core::slice::from_raw_parts(second, second_len);
        order(first, second, folds != 0)
    }
}

pub(super) unsafe extern "win64" fn hash(
    text: *const UnicodeString,
    folds: u8,
    _algorithm: u32,
    to: *mut u32,
) -> u32 {
    const MULTIPLIER: u32 = 65599;
    let letters = unsafe { letters_of(text) };
    let change = |letter: u16| if folds != 0 { upper(letter) } else { letter };
    let sum = letters.iter().fold(0_u32, |sum, &letter| {
        sum.wrapping_mul(MULTIPLIER)
            .wrapping_add(change(letter).into())
    });
    unsafe { to.write(sum) };
    SUCCESS
}

unsafe fn change_all(
    to: *mut UnicodeString,
    from: *const UnicodeString,
    allocates: bool,
    change: impl Fn(u16) -> u16,
) -> u32 {
    unsafe {
        let letters = letters_of(from);
        let len = (letters.len() * 2) as u16;
        if allocates {
            let Some(made) = take_letters::<u16>(letters.len() + 1) else {
                return NO_MEMORY;
            };
            made.add(letters.len()).write(0);
            to.write(UnicodeString {
                len,
                room: len,
                letters: made.as_ptr(),
            });
        } else if (*to).room < len {
            return BUFFER_OVERFLOW;
        }
        for (index, &letter) in letters.iter().enumerate() {
            (*to).letters.add(index).write(change(letter));
        }
        (*to).len = len;
    }
    SUCCESS
}

pub(super) unsafe extern "win64" fn to_upper(
    to: *mut UnicodeString,
    from: *const UnicodeString,
    allocates: u8,
) -> u32 {
    unsafe { change_all(to, from, allocates != 0, upper) }
}

pub(super) unsafe extern "win64" fn lower_letter(letter: u16) -> u16 {
    lower(letter)
}

pub(super) unsafe extern "win64" fn to_lower(
    to: *mut UnicodeString,
    from: *const UnicodeString,
    allocates: u8,
) -> u32 {
    unsafe { change_all(to, from, allocates != 0, lower) }
}
