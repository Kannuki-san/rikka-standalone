use rikka_nt_image::{
    Directory, FlatImage, Image, LibraryBuilder, LibraryExport, Machine, Resources,
};

#[test]
fn written_library_reads_back() {
    for machine in [Machine::X86, Machine::X64] {
        let export = |name, ordinal, byte| LibraryExport {
            name,
            ordinal,
            code: vec![byte; 5],
        };
        let library = LibraryBuilder::new(machine, "sample.dll", vec![0xc3])
            .exports([
                export(Some("Second"), 7, 2),
                export(Some("First"), 5, 1),
                export(None, 6, 3),
            ])
            .imports("kernel32.dll", &["Sleep", "ExitProcess"])
            .version([32, 0, 16, 2085])
            .build();
        let flat = Image::parse(&library.bytes).unwrap().flatten().unwrap();
        assert_eq!(flat.headers().machine, machine);
        let exports = flat.exports().unwrap();
        for (name, byte) in [("First", 1), ("Second", 2)] {
            let at = exports.find(name).unwrap().unwrap() as usize;
            assert_eq!(flat.bytes()[at..at + 5], [byte; 5], "{name}");
        }
        let resources = Resources::of(flat.bytes(), flat.headers()).unwrap();
        let version = resources.find(16, Some(1)).unwrap();
        let numbers = version[40..].as_chunks::<4>().0.iter().take(4);
        let numbers: Vec<_> = numbers.map(|number| u32::from_le_bytes(*number)).collect();
        assert_eq!(numbers, [0xfeef_04bd, 0x1_0000, 32 << 16, 16 << 16 | 2085]);
        assert_eq!(library.imports_at.len(), 2);
        let name_at = library.imports_at.iter().map(|at| {
            let at = *at as usize;
            let name = u32::from_le_bytes(flat.bytes()[at..at + 4].try_into().unwrap());
            &flat.bytes()[name as usize + 2..]
        });
        for (bytes, name) in name_at.zip(["Sleep", "ExitProcess"]) {
            assert!(bytes.starts_with(name.as_bytes()), "{name}");
        }
    }
}

#[test]
fn exports_go_to_other_libraries() {
    for machine in [Machine::X86, Machine::X64] {
        let export = |name| LibraryExport {
            name: Some(name),
            ordinal: name.len() as u16,
            code: vec![0xc3],
        };
        let library = LibraryBuilder::new(machine, "sample.dll", vec![0xc3])
            .exports([export("Stays"), export("Goes"), export("Follows")])
            .build();
        let mut flat = Image::parse(&library.bytes).unwrap().flatten().unwrap();
        let stays = flat.exports().unwrap().find("Stays").unwrap();
        for (name, to) in [("Goes", "other.Goes"), ("Follows", "third.Name")] {
            flat.forward(name, to).unwrap();
        }
        assert!(flat.forward("Missing", "other.Missing").is_err());
        let flat = FlatImage::from_bytes(flat.bytes().to_vec()).unwrap();
        let (start, len) = flat.headers().directory(Directory::Export).unwrap();
        let exports = flat.exports().unwrap();
        assert_eq!(exports.find("Stays").unwrap(), stays);
        for (name, to) in [("Goes", "other.Goes\0"), ("Follows", "third.Name\0")] {
            let at = exports.find(name).unwrap().unwrap();
            assert!((start..start + len).contains(&at), "{name}");
            assert!(
                flat.bytes()[at as usize..].starts_with(to.as_bytes()),
                "{name}"
            );
        }
    }
}
