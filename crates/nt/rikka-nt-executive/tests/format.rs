use std::ffi::CString;

use rikka_nt_executive::{Unit, format};

fn letter_of(unit: Unit) -> u16 {
    match unit {
        Unit::Byte(byte) => byte.into(),
        Unit::Wide(letter) => letter,
    }
}

fn narrow(text: &str, arguments: &[u64]) -> String {
    let text = CString::new(text).unwrap();
    let mut written = Vec::new();
    unsafe {
        format(
            text.as_ptr().cast::<u8>(),
            arguments.as_ptr(),
            &mut |unit| written.push(letter_of(unit)),
        );
    }
    String::from_utf16(&written).unwrap()
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

#[test]
fn numbers_are_written_like_printf() {
    let cases: [(&str, u64, &str); 22] = [
        ("%d", -5_i64 as u64, "-5"),
        ("%d", 0xffff_ffff_0000_0007, "7"),
        ("%u", u64::MAX, "4294967295"),
        ("%lu", 12, "12"),
        ("%llu", u64::MAX, "18446744073709551615"),
        ("%I64d", i64::MIN as u64, "-9223372036854775808"),
        ("%hu", 0x1_0002, "2"),
        ("%hhx", 0x1ff, "ff"),
        ("%08x", 0xbeef, "0000beef"),
        ("%#x", 0xbeef, "0xbeef"),
        ("%#010X", 0xbeef, "0X0000BEEF"),
        ("%#x", 0, "0"),
        ("%o", 8, "10"),
        ("[%5d]", 42, "[   42]"),
        ("[%-5d]", 42, "[42   ]"),
        ("[%05d]", -42_i64 as u64, "[-0042]"),
        ("[%+.3d]", 7, "[+007]"),
        ("[%.0d]", 0, "[]"),
        ("%p", 0xffff_f800_1234_abcd, "FFFFF8001234ABCD"),
        ("%c", 0x41, "A"),
        ("100%%", 0, "100%"),
        ("%k", 0, "%k"),
    ];
    for (text, value, written) in cases {
        assert_eq!(narrow(text, &[value]), written, "{text}");
    }
    assert_eq!(narrow("[%*.*x]", &[6, 3, 10]), "[   00a]");
}

#[test]
fn texts_are_narrow_wide_and_counted() {
    #[repr(C)]
    struct Counted(u16, u16, *const u8);
    let letters = wide("ドライバーabc");
    let bytes = CString::new("bytes").unwrap();
    let counted = Counted(10, 10, letters.as_ptr().cast());
    let bytes_counted = Counted(3, 5, bytes.as_ptr().cast());
    let (letters_at, bytes_at) = (letters.as_ptr() as u64, bytes.as_ptr() as u64);
    let (counted, bytes_counted) = (&raw const counted as u64, &raw const bytes_counted as u64);
    let cases = [
        ("%s", bytes_at, "bytes"),
        ("%hs", bytes_at, "bytes"),
        ("%.2s", bytes_at, "by"),
        ("[%7s]", bytes_at, "[  bytes]"),
        ("[%-7s]", bytes_at, "[bytes  ]"),
        ("%ws", letters_at, "ドライバーabc"),
        ("%S", letters_at, "ドライバーabc"),
        ("%ls", letters_at, "ドライバーabc"),
        ("%wZ", counted, "ドライバー"),
        ("%Z", bytes_counted, "byt"),
        ("%s", 0, "(null)"),
        ("%wZ", 0, "(null)"),
    ];
    for (text, value, written) in cases {
        assert_eq!(narrow(text, &[value]), written, "{text}");
    }

    let text = wide("%s %S %d");
    let arguments = [letters_at, bytes_at, 3];
    let mut written = Vec::new();
    unsafe {
        format(text.as_ptr(), arguments.as_ptr(), &mut |unit| {
            written.push(letter_of(unit))
        })
    };
    assert_eq!(
        String::from_utf16(&written).unwrap(),
        "ドライバーabc bytes 3"
    );
}
