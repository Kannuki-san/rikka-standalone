pub(crate) const BASE: u64 = 0x1_8000_0000;
pub(crate) const TEXT: u32 = 0x1000;
pub(crate) const DATA: u32 = 0x2000;
pub(crate) const RELOCATIONS: u32 = 0x3000;
pub(crate) const IMAGE_SIZE: u32 = 0x4000;

const PE: usize = 0x80;
pub(crate) const OPTIONAL: usize = PE + 24;
const OPTIONAL_LEN: usize = 240;
const SECTIONS: usize = OPTIONAL + OPTIONAL_LEN;
const FILE_ALIGNMENT: usize = 0x200;

pub(crate) fn put(bytes: &mut [u8], at: usize, value: &[u8]) {
    bytes[at..at + value.len()].copy_from_slice(value);
}

pub(crate) fn stub(number: u32) -> Vec<u8> {
    let mut code = vec![0x4c, 0x8b, 0xd1, 0xb8];
    code.extend(number.to_le_bytes());
    code.extend([
        0xf6, 0x04, 0x25, 0x08, 0x03, 0xfe, 0x7f, 0x01, 0x75, 0x03, 0x0f, 0x05, 0xc3, 0xcd, 0x2e,
        0xc3,
    ]);
    code
}

pub(crate) fn library(functions: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut text = Vec::new();
    let mut addresses = Vec::new();
    for (_, code) in functions {
        addresses.push(TEXT + text.len() as u32);
        text.extend(code);
        text.resize(text.len().next_multiple_of(16), 0xcc);
    }

    let count = functions.len();
    let table = DATA as usize + 8;
    let functions_at = table + 40;
    let names_at = functions_at + count * 4;
    let ordinals_at = names_at + count * 4;
    let mut strings_at = ordinals_at + count * 2;
    let mut data = vec![0; FILE_ALIGNMENT];
    let local = |address: usize| address - DATA as usize;
    put(&mut data, 0, &(BASE + u64::from(TEXT)).to_le_bytes());
    for (offset, value) in [
        (24, count),
        (28, functions_at),
        (32, names_at),
        (36, ordinals_at),
    ] {
        put(
            &mut data,
            local(table) + offset,
            &(value as u32).to_le_bytes(),
        );
    }
    for (index, (name, _)) in functions.iter().enumerate() {
        put(
            &mut data,
            local(functions_at) + index * 4,
            &addresses[index].to_le_bytes(),
        );
        put(
            &mut data,
            local(names_at) + index * 4,
            &(strings_at as u32).to_le_bytes(),
        );
        put(
            &mut data,
            local(ordinals_at) + index * 2,
            &(index as u16).to_le_bytes(),
        );
        put(&mut data, local(strings_at), name.as_bytes());
        strings_at += name.len() + 1;
    }

    let mut relocations = Vec::new();
    relocations.extend(DATA.to_le_bytes());
    relocations.extend(12u32.to_le_bytes());
    relocations.extend(0xa000u16.to_le_bytes());
    relocations.extend(0u16.to_le_bytes());

    let mut file = vec![0; FILE_ALIGNMENT * 2];
    put(&mut file, 0, b"MZ");
    put(&mut file, 0x3c, &(PE as u32).to_le_bytes());
    put(&mut file, PE, b"PE\0\0");
    put(&mut file, PE + 4, &0x8664u16.to_le_bytes());
    put(&mut file, PE + 6, &3u16.to_le_bytes());
    put(&mut file, PE + 20, &(OPTIONAL_LEN as u16).to_le_bytes());
    put(&mut file, OPTIONAL, &0x20bu16.to_le_bytes());
    put(&mut file, OPTIONAL + 24, &BASE.to_le_bytes());
    for (offset, value) in [
        (16, TEXT),
        (32, 0x1000),
        (56, IMAGE_SIZE),
        (60, FILE_ALIGNMENT as u32 * 2),
        (108, 16),
        (112, table as u32),
        (116, 40),
        (112 + 5 * 8, RELOCATIONS),
        (116 + 5 * 8, relocations.len() as u32),
    ] {
        put(&mut file, OPTIONAL + offset, &value.to_le_bytes());
    }
    put(&mut file, OPTIONAL + 68, &3u16.to_le_bytes());

    let sections = [
        (*b".text\0\0\0", TEXT, text, 0x6000_0020u32),
        (*b".data\0\0\0", DATA, data, 0xc000_0040),
        (*b".reloc\0\0", RELOCATIONS, relocations, 0x4200_0040),
    ];
    for (index, (name, address, contents, flags)) in sections.into_iter().enumerate() {
        let at = SECTIONS + index * 40;
        put(&mut file, at, &name);
        let padded = contents.len().next_multiple_of(FILE_ALIGNMENT) as u32;
        let offset = file.len() as u32;
        for (field, value) in [
            (8, contents.len() as u32),
            (12, address),
            (16, padded),
            (20, offset),
            (36, flags),
        ] {
            put(&mut file, at + field, &value.to_le_bytes());
        }
        file.extend(contents);
        file.resize(file.len().next_multiple_of(FILE_ALIGNMENT), 0);
    }
    file
}
