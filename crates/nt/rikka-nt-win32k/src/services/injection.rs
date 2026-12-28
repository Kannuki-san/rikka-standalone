use rikka_nt_abi::Plain;
use rikka_nt_kernel::subsystem::{User, set_last_error};

use super::input::{use_keyboard, use_mouse};
use super::session;

const ERROR_INVALID_PARAMETER: u32 = 87;
const MOST: u32 = 256;

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(super) struct Key {
    codes: u32,
    flags: u32,
    time: u32,
    padding: u32,
    extra: u64,
}

unsafe impl Plain for Key {}

type Mouse = [u32; 8];

fn read<T: Plain>(from: User<T>, count: u32) -> Option<Vec<T>> {
    let is_sensible = (1..=MOST).contains(&count);
    let given = is_sensible
        .then(|| from.read_all(count as usize).ok())
        .flatten();
    if given.is_none() {
        set_last_error(ERROR_INVALID_PARAMETER);
    }
    given
}

pub(super) fn keyboard(from: User<Key>, count: u32) -> bool {
    let (Some(session), Some(keys)) = (session(), read(from, count)) else {
        return false;
    };
    for key in keys {
        use_keyboard(session, key.codes, key.flags);
    }
    true
}

pub(super) fn mouse(from: User<Mouse>, count: u32) -> bool {
    let (Some(session), Some(moves)) = (session(), read(from, count)) else {
        return false;
    };
    for words in moves {
        use_mouse(session, &words);
    }
    true
}
