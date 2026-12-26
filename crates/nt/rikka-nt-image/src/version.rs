use rikka_encoding::to_utf16_bytes;

const ALIGNMENT: usize = 4;

fn part(name: &str, value: &[u8], text_len: Option<usize>, children: &[Vec<u8>]) -> Vec<u8> {
    let value_len = text_len.unwrap_or(value.len());
    let mut bytes = vec![0; 2];
    bytes.extend((value_len as u16).to_le_bytes());
    bytes.extend(u16::from(text_len.is_some()).to_le_bytes());
    bytes.extend(wide(name));
    let align = |bytes: &mut Vec<u8>| bytes.resize(bytes.len().next_multiple_of(ALIGNMENT), 0);
    align(&mut bytes);
    bytes.extend(value);
    for child in children {
        align(&mut bytes);
        bytes.extend(child);
    }
    let len = bytes.len() as u16;
    bytes[..2].copy_from_slice(&len.to_le_bytes());
    bytes
}

fn wide(text: &str) -> Vec<u8> {
    to_utf16_bytes(&format!("{text}\0"))
}

pub(crate) fn describe(name: &str, version: [u16; 4]) -> Vec<u8> {
    const SIGNATURE: u32 = 0xfeef_04bd;
    const STRUCTURE_VERSION: u32 = 0x0001_0000;
    const KNOWN_FLAGS: u32 = 0x3f;
    const FOR_NT: u32 = 0x0004_0004;
    const IS_LIBRARY: u32 = 2;
    const ENGLISH: u16 = 0x0409;
    const UTF_16: u16 = 0x04b0;
    let [first, second, third, fourth] = version.map(u32::from);
    let halves = [first << 16 | second, third << 16 | fourth];
    let fixed = [
        SIGNATURE,
        STRUCTURE_VERSION,
        halves[0],
        halves[1],
        halves[0],
        halves[1],
        KNOWN_FLAGS,
        0,
        FOR_NT,
        IS_LIBRARY,
        0,
        0,
        0,
    ];
    let fixed: Vec<u8> = fixed.into_iter().flat_map(u32::to_le_bytes).collect();
    let number = version.map(|part| part.to_string()).join(".");
    let texts = [
        ("CompanyName", "Rikka"),
        ("FileDescription", name),
        ("FileVersion", &number),
        ("InternalName", name),
        ("OriginalFilename", name),
        ("ProductName", "Rikka"),
        ("ProductVersion", &number),
    ];
    let texts = texts.map(|(key, text)| {
        let text = wide(text);
        part(key, &text, Some(text.len() / 2), &[])
    });
    let table = part(&format!("{ENGLISH:04X}{UTF_16:04X}"), &[], Some(0), &texts);
    let language = [ENGLISH, UTF_16].map(u16::to_le_bytes).concat();
    let languages = part("Translation", &language, None, &[]);
    part(
        "VS_VERSION_INFO",
        &fixed,
        None,
        &[
            part("StringFileInfo", &[], Some(0), &[table]),
            part("VarFileInfo", &[], Some(0), &[languages]),
        ],
    )
}
