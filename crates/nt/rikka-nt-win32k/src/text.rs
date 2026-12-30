use rikka_nt_abi::{NtStatus, Plain, UnicodeString};
use rikka_nt_kernel::subsystem::{CodePage, User, code_page, copy_in, copy_out, from_utf16_bytes};

const IS_ANSI: u32 = 1 << 31;
const TEXT_LIMIT: usize = 0x10_0000;

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub(crate) struct LargeString {
    pub(crate) len: u32,
    pub(crate) capacity: u32,
    pub(crate) buffer: u64,
}

unsafe impl Plain for LargeString {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NameOrAtom {
    Name(String),
    Atom(u16),
}

pub(crate) fn has_wide_letters() -> bool {
    code_page().leads().is_some()
}

pub(crate) fn to_ansi_within(text: &str, room: usize) -> Vec<u8> {
    let mut narrower = code_page().narrower();
    let mut bytes = Vec::with_capacity(text.len().min(room));
    for unit in text.encode_utf16() {
        let letter = narrower.next(unit);
        if bytes.len() + letter.len() > room {
            return bytes;
        }
        bytes.extend_from_slice(&letter);
    }
    bytes
}

pub(crate) fn to_ansi(text: &str) -> Vec<u8> {
    to_ansi_within(text, usize::MAX)
}

pub(crate) fn from_ansi(bytes: &[u8]) -> String {
    read_letters(code_page(), bytes)
}

pub(crate) fn read_letters(page: CodePage<'_>, bytes: &[u8]) -> String {
    let mut widener = page.widener();
    let mut units = Vec::with_capacity(bytes.len());
    for byte in bytes {
        units.extend_from_slice(&widener.next(*byte));
    }
    units.extend_from_slice(&widener.finish());
    String::from_utf16_lossy(&units)
}

impl LargeString {
    pub(crate) fn text(&self) -> Result<String, NtStatus> {
        let mut bytes = vec![0; (self.len as usize).min(TEXT_LIMIT)];
        copy_in(self.buffer, &mut bytes)?;
        if self.capacity & IS_ANSI != 0 {
            Ok(from_ansi(&bytes))
        } else {
            from_utf16_bytes(&bytes)
        }
    }
}

pub(crate) fn read_terminated(at: u64, is_ansi: bool) -> Result<String, NtStatus> {
    if is_ansi {
        let bytes = (0..TEXT_LIMIT)
            .map(|index| User::<u8>::new(at).at(index).read())
            .take_while(|byte| *byte != Ok(0))
            .collect::<Result<Vec<u8>, _>>()?;
        return Ok(from_ansi(&bytes));
    }
    User::<u16>::new(at).read_text()
}

pub(crate) fn write_terminated(
    at: u64,
    capacity: usize,
    text: &str,
    is_ansi: bool,
) -> Result<usize, NtStatus> {
    if capacity == 0 {
        return Ok(0);
    }
    if is_ansi {
        let mut bytes = to_ansi_within(text, capacity - 1);
        let len = bytes.len();
        bytes.push(0);
        copy_out(at, &bytes)?;
        return Ok(len);
    }
    let mut units: Vec<u16> = text.encode_utf16().take(capacity - 1).collect();
    let len = units.len();
    units.push(0);
    User::new(at).write_all(&units)?;
    Ok(len)
}

pub(crate) fn fill(string: User<UnicodeString>, text: &str) -> Result<usize, NtStatus> {
    let given = string.read()?;
    let written = write_terminated(
        given.buffer,
        usize::from(given.maximum_length) / 2,
        text,
        false,
    )?;
    string.write(UnicodeString {
        length: (written * 2) as u16,
        ..given
    })?;
    Ok(written)
}

pub(crate) fn read_name(at: User<UnicodeString>) -> Result<NameOrAtom, NtStatus> {
    let string = at.read()?;
    if string.length == 0 && string.buffer < 0x1_0000 {
        return Ok(NameOrAtom::Atom(string.buffer as u16));
    }
    let mut bytes = vec![0; usize::from(string.length)];
    copy_in(string.buffer, &mut bytes)?;
    from_utf16_bytes(&bytes).map(NameOrAtom::Name)
}
