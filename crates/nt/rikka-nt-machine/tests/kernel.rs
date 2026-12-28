use rikka_nt_image::{FlatImage, Resources, Subsystem};
use rikka_nt_machine::{Error, KernelImage, Segment};

const BASE: u64 = 0xffff_f800_0000_0000;
const VERSION: [u16; 4] = [10, 0, 26100, 4349];
const DATA: u64 = 0x1000;
const TABLES: u64 = 0x1100;
const MOVED: u64 = 0x1200;
const EXPORTS: u64 = 0x1240;
const SECTIONS: u64 = 0x1300;
const SECTION_NAME: u64 = 0x240;
const EXPORT_NAME: u64 = 0x280;
const PROGRAM: u64 = 0x1000;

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
    let mut file = vec![0; 0x1400];
    file[..6].copy_from_slice(b"\x7fELF\x02\x01");
    put(&mut file, 16, &[3 | 62 << 16 | 1 << 32, 0x200, 64]);
    put(&mut file, 40, &[SECTIONS]);
    put(&mut file, 56, &[3 | 2 << 32 | 1 << 48]);
    put(&mut file, 64, &program_header(1, 5, 0, 0x1000, 0x1000));
    put(&mut file, 120, &program_header(1, 6, DATA, 0x400, 0x2800));
    put(&mut file, 176, &program_header(2, 6, DATA, 0x50, 0x50));
    let dynamic = [7, TABLES, 8, 24, 36, TABLES + 0x20, 35, 16, 0, 0];
    put(&mut file, DATA, &dynamic);
    put(&mut file, TABLES, &[MOVED + 0x80, 8, 0x40]);
    put(&mut file, TABLES + 0x20, &[MOVED, 0b101_0000_1011]);
    put(&mut file, MOVED, &[1, 2, 3, 4]);
    put(&mut file, EXPORTS, &[EXPORT_NAME, 6, 0x210]);
    put(&mut file, SECTIONS, &[0, 0, EXPORTS, EXPORTS, 24]);
    put(&mut file, SECTIONS + 64, &[14, 0, 0, SECTION_NAME, 32]);
    file[SECTION_NAME as usize..][..13].copy_from_slice(b"rikka_exports");
    file[EXPORT_NAME as usize..][..6].copy_from_slice(b"ZwWait");
    file
}

fn word(image: &KernelImage, at: u64) -> u64 {
    let at = (PROGRAM + at) as usize;
    u64::from_le_bytes(*image.bytes[at..].first_chunk().unwrap())
}

fn load(file: &[u8]) -> Result<KernelImage, Error> {
    KernelImage::load(file, BASE, VERSION, &[])
}

#[test]
fn a_kernel_is_laid_out_and_moved() {
    let image = load(&program()).unwrap();
    assert_eq!(image.entry, BASE + PROGRAM + 0x200);
    let segment = |range, writes, executes| Segment {
        range,
        writes,
        executes,
    };
    let segments = [
        segment(0x1000..0x2000, false, true),
        segment(0x2000..0x5000, true, false),
        segment(0..0x1000, false, false),
        segment(0x5000..image.bytes.len() as u64, false, false),
    ];
    assert_eq!(image.segments, segments);
    let moved: Vec<u64> = (0..4)
        .map(|index| word(&image, MOVED + index * 8))
        .collect();
    assert_eq!(
        moved,
        [1, 2, 0, 4].map(|at| if at == 0 { 3 } else { BASE + PROGRAM + at })
    );
    assert_eq!(word(&image, MOVED + 0x80), BASE + PROGRAM + 0x40);
}

#[test]
fn drivers_find_everything_in_the_kernel() {
    let lent = ["RtlLent", "ZwWait"].map(str::to_owned);
    let kernel = KernelImage::load(&program(), BASE, VERSION, &lent).unwrap();
    let own = BASE + PROGRAM + 0x210;
    assert_eq!(kernel.exports.get("ZwWait"), Some(&own));
    assert_eq!(kernel.loans.keys().collect::<Vec<_>>(), ["RtlLent"]);
    let loan = kernel.loans["RtlLent"];
    let holds_loan = |segment: &&Segment| segment.range.contains(&(loan - BASE));
    assert!(kernel.segments.iter().find(holds_loan).unwrap().executes);
    let image = FlatImage::from_bytes(kernel.bytes.clone()).unwrap();
    let headers = image.headers();
    assert_eq!(headers.subsystem, Subsystem::Native);
    assert_eq!(headers.image_size as usize, kernel.bytes.len());
    assert_eq!(BASE + u64::from(headers.entry_point), kernel.entry);
    let exports = image.exports().unwrap();
    for (name, address) in [("ZwWait", own), ("RtlLent", loan)] {
        let found = exports.find(name).unwrap().unwrap();
        assert_eq!(BASE + u64::from(found), address, "{name}");
    }
    assert_eq!(exports.find("ZwMissing").unwrap(), None);
    let resources = Resources::of(image.bytes(), headers).unwrap();
    let version = resources.find(16, Some(1)).unwrap();
    let numbers = version[48..].as_chunks::<4>().0.iter().take(2);
    let numbers: Vec<_> = numbers.map(|number| u32::from_le_bytes(*number)).collect();
    assert_eq!(numbers, [10 << 16, 26100 << 16 | 4349]);
}

#[test]
fn damaged_kernels_are_refused() {
    let whole = program();
    for len in [0, 5, 63, 100, 0x800, 0x1200, 0x1310] {
        let cut = load(&whole[..len]);
        assert!(matches!(cut, Err(Error::Kernel(_))), "{len}");
    }
    let mut far = whole.clone();
    put(&mut far, TABLES, &[u64::MAX - 3]);
    assert!(load(&far).is_err());
    let mut symbolic = whole.clone();
    put(&mut symbolic, TABLES + 8, &[1 << 32 | 6]);
    assert!(load(&symbolic).is_err());
    let mut lost = whole.clone();
    put(&mut lost, 24, &[DATA]);
    assert!(load(&lost).is_err());
    let mut nameless = whole.clone();
    nameless[SECTION_NAME as usize] = b'x';
    assert!(load(&nameless).is_err());
    let mut outside = whole;
    put(&mut outside, EXPORTS + 16, &[0x9000]);
    assert!(load(&outside).is_err());
}
