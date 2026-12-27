use rikka_nt_executive::{Capitals, CodePage};

const HEAD_LEN: usize = 13;
const LEAD: u8 = 0x83;
const TRAIL: u8 = 0x68;
const LETTER: u16 = 0x30c9;
const UNKNOWN_WIDE: u16 = 0x30fb;

fn page(is_double: bool) -> Vec<u16> {
    let mut words = vec![0; HEAD_LEN];
    words[0] = HEAD_LEN as u16;
    words[1] = 932;
    words[4] = UNKNOWN_WIDE;
    let mut tables: Vec<u16> = (0..256).collect();
    tables[0xb1] = 0xff71;
    tables.push(0);
    tables.push(is_double.into());
    if is_double {
        let mut leads = vec![0; 256];
        leads[usize::from(LEAD)] = 256;
        let mut trails = vec![UNKNOWN_WIDE; 256];
        trails[usize::from(TRAIL)] = LETTER;
        tables.extend(leads);
        tables.extend(trails);
    }
    words.push(tables.len() as u16);
    words.extend(tables);
    let known = |letter: u16| match letter {
        0..0x80 => letter,
        0xff71 => 0xb1,
        LETTER if is_double => u16::from_be_bytes([LEAD, TRAIL]),
        _ => b'?'.into(),
    };
    let narrow: Vec<u16> = (0..=u16::MAX).map(known).collect();
    if is_double {
        words.extend(narrow);
    } else {
        let pairs = narrow.as_chunks::<2>().0;
        words.extend(pairs.iter().map(|[low, high]| low | high << 8));
    }
    words
}

fn narrow(page: &CodePage<'_>, text: &[u16]) -> Vec<u8> {
    let mut narrower = page.narrower();
    let mut written: Vec<u8> = Vec::new();
    for &letter in text {
        written.extend(&*narrower.next(letter));
    }
    written.extend(&*narrower.finish());
    written
}

fn widen(page: &CodePage<'_>, text: &[u8]) -> String {
    let mut widener = page.widener();
    let mut read: Vec<u16> = Vec::new();
    for &byte in text {
        read.extend(&*widener.next(byte));
    }
    read.extend(&*widener.finish());
    String::from_utf16(&read).unwrap()
}

fn letters(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

#[test]
fn letters_of_two_bytes_are_read_and_written() {
    let words = page(true);
    let page = CodePage::of(&words).unwrap();
    assert_eq!(page.number(), 932);
    assert_eq!(narrow(&page, &letters("aドｱ漢")), b"a\x83h\xb1?");
    assert_eq!(widen(&page, b"a\x83h\xb1"), "aドｱ");
    assert_eq!(widen(&page, b"\x83\x01b\x83"), "・b・");
    assert_ne!(page.leads().unwrap()[usize::from(LEAD)], 0);
}

#[test]
fn letters_of_one_byte_are_read_and_written() {
    let words = page(false);
    let page = CodePage::of(&words).unwrap();
    assert_eq!(narrow(&page, &letters("aドｱ")), b"a?\xb1");
    assert_eq!(widen(&page, b"a\xb1"), "aｱ");
    assert!(page.leads().is_none());
}

#[test]
fn utf8_needs_no_tables() {
    let page = CodePage::UTF8;
    let text = "aéド😀";
    assert_eq!(narrow(&page, &letters(text)), text.as_bytes());
    assert_eq!(widen(&page, text.as_bytes()), text);
    assert_eq!(
        narrow(&page, &[0xd83d, b'a'.into(), 0xd83d]),
        "\u{fffd}a\u{fffd}".as_bytes()
    );
    assert_eq!(
        widen(&page, b"\xe3\x83a\xff\xe3"),
        "\u{fffd}a\u{fffd}\u{fffd}"
    );
}

#[test]
fn damaged_tables_are_refused() {
    let words = page(true);
    for len in [0, 1, HEAD_LEN, 200, words.len() - 1] {
        assert!(CodePage::of(&words[..len]).is_none(), "{len}");
    }
    assert!(Capitals::of(&[1, 9]).is_none());
}

#[test]
fn capitals_come_from_the_table() {
    let mut upper = vec![0; 0x130];
    upper[..0x100].fill(0x100);
    upper[0] = 0x110;
    upper[0x100..0x110].fill(0x120);
    upper[0x110..0x120].fill(0x120);
    upper[0x116] = 0x130;
    upper.extend([0; 16]);
    upper[0x131] = (-32_i16) as u16;
    let mut words = vec![1, upper.len() as u16 + 1];
    words.extend(&upper);
    words.push(0);
    words.extend([0; 0x130]);
    let capitals = Capitals::of(&words).unwrap();
    assert_eq!(capitals.upper(b'a'.into()), b'A'.into());
    assert_eq!(capitals.upper(b'b'.into()), b'b'.into());
    assert_eq!(capitals.lower(b'A'.into()), b'A'.into());
}
