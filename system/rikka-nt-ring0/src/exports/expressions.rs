use core::slice;

use crate::driver::UnicodeString;
use crate::nls;

const STAR: u16 = b'*' as u16;
const QUESTION: u16 = b'?' as u16;
const DOT: u16 = b'.' as u16;
const DOS_STAR: u16 = b'<' as u16;
const DOS_QUESTION: u16 = b'>' as u16;
const DOS_DOT: u16 = b'"' as u16;

unsafe fn letters<'a>(text: *const UnicodeString) -> &'a [u16] {
    unsafe {
        let UnicodeString { len, letters, .. } = text.read();
        if len == 0 {
            return &[];
        }
        slice::from_raw_parts(letters, usize::from(len / 2))
    }
}

fn is_equal(first: u16, second: u16, ignores_case: bool) -> bool {
    first == second || ignores_case && nls::upper(first) == nls::upper(second)
}

fn fits(mut pattern: &[u16], mut name: &[u16], ignores_case: bool) -> bool {
    let last_dot = |name: &[u16]| name.iter().rposition(|&letter| letter == DOT);
    let mut retry: Option<(&[u16], &[u16])> = None;
    loop {
        let step = match (pattern.first(), name.first()) {
            (None, None) => return true,
            (Some(&STAR | &DOS_STAR), _) if pattern.len() == 1 && pattern[0] == STAR => {
                return true;
            }
            (Some(&wild @ (STAR | DOS_STAR)), _) => {
                let may_take_more = wild == STAR || last_dot(name).is_some_and(|dot| dot > 0);
                let takes_rest = wild == DOS_STAR && last_dot(name).is_none();
                if takes_rest && pattern.len() == 1 {
                    return true;
                }
                retry = (!name.is_empty() && (may_take_more || takes_rest))
                    .then(|| (pattern, &name[1..]))
                    .or(retry);
                Some((1, 0))
            }
            (Some(&DOS_QUESTION), None | Some(&DOT)) => Some((1, 0)),
            (Some(&DOS_DOT), None) => Some((1, 0)),
            (Some(&DOS_DOT), Some(&DOT)) => Some((1, 1)),
            (Some(&(QUESTION | DOS_QUESTION)), Some(_)) => Some((1, 1)),
            (Some(&wanted), Some(&letter)) if is_equal(wanted, letter, ignores_case) => {
                Some((1, 1))
            }
            _ => None,
        };
        if let Some((of_pattern, of_name)) = step {
            pattern = &pattern[of_pattern..];
            name = &name[of_name..];
        } else if let Some(other) = retry.take() {
            (pattern, name) = other;
        } else {
            return false;
        }
    }
}

pub(super) unsafe extern "win64" fn matches(
    pattern: *const UnicodeString,
    name: *const UnicodeString,
    ignores_case: u8,
    _upper: *const u16,
) -> u8 {
    unsafe { fits(letters(pattern), letters(name), ignores_case != 0) }.into()
}

pub(super) unsafe extern "win64" fn are_equal(
    first: *const UnicodeString,
    second: *const UnicodeString,
    ignores_case: u8,
    _upper: *const u16,
) -> u8 {
    let (first, second) = unsafe { (letters(first), letters(second)) };
    let mut pairs = first.iter().zip(second);
    let is_same = first.len() == second.len()
        && pairs.all(|(&first, &second)| is_equal(first, second, ignores_case != 0));
    is_same.into()
}

pub(super) unsafe extern "win64" fn find_part(
    whole: *const UnicodeString,
    part: *const UnicodeString,
    ignores_case: u8,
) -> *const u16 {
    let (whole, part) = unsafe { (letters(whole), letters(part)) };
    let ignores_case = ignores_case != 0;
    let starts_here = |rest: &[u16]| {
        let mut pairs = rest.iter().zip(part);
        pairs.all(|(&first, &second)| is_equal(first, second, ignores_case))
    };
    if part.is_empty() {
        return whole.as_ptr();
    }
    let mut places = whole.windows(part.len());
    places
        .find(|rest| starts_here(rest))
        .map_or(core::ptr::null(), <[u16]>::as_ptr)
}

pub(super) unsafe extern "win64" fn ends_with(
    suffix: *const UnicodeString,
    whole: *const UnicodeString,
    ignores_case: u8,
) -> u8 {
    let (suffix, whole) = unsafe { (letters(suffix), letters(whole)) };
    let rest = whole.len().checked_sub(suffix.len()).map(|at| &whole[at..]);
    let ignores_case = ignores_case != 0;
    let ends = rest.is_some_and(|rest| {
        let mut pairs = rest.iter().zip(suffix);
        pairs.all(|(&first, &second)| is_equal(first, second, ignores_case))
    });
    ends.into()
}
