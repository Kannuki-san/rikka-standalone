use rikka_encoding::Encoding;
use rikka_nt_abi::{NtStatus, Plain, UnicodeString};
use rikka_nt_kernel::subsystem::{User, code_page, copy_in, copy_out, from_utf16_bytes};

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

fn ansi() -> &'static Encoding {
    use rikka_encoding::*;

    match code_page() {
        874 => WINDOWS_874,
        932 => SHIFT_JIS,
        936 => GBK,
        949 => EUC_KR,
        950 => BIG5,
        1250 => WINDOWS_1250,
        1251 => WINDOWS_1251,
        1253 => WINDOWS_1253,
        1254 => WINDOWS_1254,
        1255 => WINDOWS_1255,
        1256 => WINDOWS_1256,
        1257 => WINDOWS_1257,
        1258 => WINDOWS_1258,
        65001 => UTF_8,
        _ => WINDOWS_1252,
    }
}

pub(crate) fn to_ansi(text: &str) -> Vec<u8> {
    ansi().encode(text).0.into_owned()
}

pub(crate) fn from_ansi(bytes: &[u8]) -> String {
    ansi().decode_without_bom_handling(bytes).0.into_owned()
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
        let mut bytes = to_ansi(text);
        bytes.truncate(capacity - 1);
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
