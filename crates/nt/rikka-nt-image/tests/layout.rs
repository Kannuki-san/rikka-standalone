use rikka_nt_image::{Error, FlatImage, Image, Machine, Protection, Subsystem};

use crate::support::{BASE, DATA, IMAGE_SIZE, TEXT, library};

fn pointer(image: &FlatImage) -> u64 {
    let at = DATA as usize;
    u64::from_le_bytes(image.bytes()[at..at + 8].try_into().unwrap())
}

#[test]
fn sections_land_at_their_addresses() {
    let file = library(&[("Run", vec![0x90, 0xc3])]);
    let image = Image::parse(&file).unwrap();
    let headers = image.headers();
    assert_eq!(headers.machine, Machine::X64);
    assert_eq!(headers.subsystem, Subsystem::WindowsConsole);
    assert_eq!(
        headers.sections[0].protection,
        Protection {
            read: true,
            write: false,
            execute: true
        }
    );

    let flat = image.flatten().unwrap();
    assert_eq!(flat.bytes().len(), IMAGE_SIZE as usize);
    assert_eq!(flat.bytes()[TEXT as usize..][..2], [0x90, 0xc3]);
    assert_eq!(pointer(&flat), BASE + u64::from(TEXT));
}

#[test]
fn relocation_moves_pointers_and_header() {
    let file = library(&[("Run", vec![0xc3])]);
    let mut flat = Image::parse(&file).unwrap().flatten().unwrap();
    let base = 0x7ff8_1234_0000;
    flat.relocate(base).unwrap();
    assert_eq!(pointer(&flat), base + u64::from(TEXT));

    let reread = FlatImage::from_bytes(flat.bytes().to_vec()).unwrap();
    assert_eq!(reread.headers().preferred_base, base);
}

#[test]
fn malformed_files_are_refused() {
    let file = library(&[("Run", vec![0xc3])]);
    assert_eq!(Image::parse(b"text").unwrap_err(), Error::Signature);
    assert_eq!(Image::parse(&file[..0x90]).unwrap_err(), Error::Truncated);
    for len in 0..file.len() {
        if let Ok(image) = Image::parse(&file[..len]) {
            let _ = image
                .flatten()
                .map(|flat| flat.system_calls().map(|calls| calls.len()));
        }
    }

    let mut outside = file.clone();
    outside[0x80 + 24 + 56..][..4].copy_from_slice(&0x2000u32.to_le_bytes());
    assert_eq!(Image::parse(&outside).unwrap_err(), Error::SectionBounds);
}
