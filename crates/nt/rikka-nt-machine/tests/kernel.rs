use rikka_nt_machine::{Error, KernelImage, Segment};

const BASE: u64 = 0xffff_f800_0000_0000;
const DATA: u64 = 0x1000;
const TABLES: u64 = 0x1100;
const MOVED: u64 = 0x1200;

fn put(file: &mut [u8], at: u64, values: &[u64]) {
    for (index, value) in values.iter().enumerate() {
        file[at as usize + index * 8..][..8].copy_from_slice(&value.to_le_bytes());
    }
}

fn program_header(kind: u64, flags: u64, address: u64, stored: u64, len: u64) -> [u64; 7] {
    [
        kind | flags << 32,
        address,
        address,
        address,
        stored,
        len,
        0x1000,
    ]
}

fn program() -> Vec<u8> {
    let mut file = vec![0; 0x1300];
    file[..6].copy_from_slice(b"\x7fELF\x02\x01");
    put(&mut file, 16, &[3 | 62 << 16 | 1 << 32, 0x200, 64]);
    put(&mut file, 56, &[3]);
    put(&mut file, 64, &program_header(1, 5, 0, 0x1000, 0x1000));
    put(&mut file, 120, &program_header(1, 6, DATA, 0x300, 0x2800));
    put(&mut file, 176, &program_header(2, 6, DATA, 0x50, 0x50));
    let dynamic = [7, TABLES, 8, 24, 36, TABLES + 0x20, 35, 16, 0, 0];
    put(&mut file, DATA, &dynamic);
    put(&mut file, TABLES, &[MOVED + 0x80, 8, 0x40]);
    put(&mut file, TABLES + 0x20, &[MOVED, 0b1011]);
    put(&mut file, MOVED, &[1, 2, 3, 4]);
    file
}

fn word(image: &KernelImage, at: u64) -> u64 {
    u64::from_le_bytes(*image.bytes[at as usize..].first_chunk().unwrap())
}

#[test]
fn a_kernel_is_laid_out_and_moved() {
    let image = KernelImage::load(&program(), BASE).unwrap();
    assert_eq!(image.entry, BASE + 0x200);
    assert_eq!(image.bytes.len(), 0x4000);
    let segments = [
        Segment {
            range: 0..0x1000,
            writes: false,
            executes: true,
        },
        Segment {
            range: 0x1000..0x4000,
            writes: true,
            executes: false,
        },
    ];
    assert_eq!(image.segments, segments);
    let moved: Vec<u64> = (0..4)
        .map(|index| word(&image, MOVED + index * 8))
        .collect();
    assert_eq!(moved, [BASE + 1, BASE + 2, 3, BASE + 4]);
    assert_eq!(word(&image, MOVED + 0x80), BASE + 0x40);
}

#[test]
fn damaged_kernels_are_refused() {
    let whole = program();
    for len in [0, 5, 63, 100, 0x800, 0x1200] {
        let cut = KernelImage::load(&whole[..len], BASE);
        assert!(matches!(cut, Err(Error::Kernel(_))), "{len}");
    }
    let mut far = whole.clone();
    put(&mut far, TABLES, &[u64::MAX - 3]);
    assert!(KernelImage::load(&far, BASE).is_err());
    let mut symbolic = whole.clone();
    put(&mut symbolic, TABLES + 8, &[1 << 32 | 6]);
    assert!(KernelImage::load(&symbolic, BASE).is_err());
    let mut lost = whole;
    put(&mut lost, 24, &[DATA]);
    assert!(KernelImage::load(&lost, BASE).is_err());
}
