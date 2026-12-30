//! The states of keys and mouse buttons, and how programs are told of them.

/// The mark of a key that is held down.
pub const HELD: u8 = 0x80;
/// The mark of a key that was pressed an odd number of times.
pub const TOGGLED: u8 = 0x01;

/// What `GetKeyState` answers: the state widened with its sign, so that
/// programs find a held key by the highest bit as well as by that of the byte.
#[must_use]
pub fn state_word(state: u8) -> i16 {
    i16::from((state & (HELD | TOGGLED)).cast_signed())
}

/// What `GetAsyncKeyState` answers, which only has the highest bit.
#[must_use]
pub fn state_word_now(state: u8) -> i16 {
    if state & HELD != 0 { i16::MIN } else { 0 }
}
