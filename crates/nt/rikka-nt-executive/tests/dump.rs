use rikka_nt_executive::dump::{
    Crash, DUMP_LEN, DebuggerData, Dump, DumpedModule, MODULE_ENTRY_LEN, MOST_STACK_LEN,
    PROCESS_LEN, THREAD_LEN,
};
use rikka_nt_executive::unwind::{Context, STACK};

const STACK_TOP: u64 = 0xffff_c000_0001_f000;

fn half(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(*bytes[at..].first_chunk().unwrap())
}

fn word(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(*bytes[at..].first_chunk().unwrap())
}

fn dump_with(modules: &[DumpedModule<'_>]) -> Box<[u8; DUMP_LEN]> {
    let mut bytes = Box::new([0xaa; DUMP_LEN]);
    let mut context = Context::EMPTY;
    context.registers[STACK] = STACK_TOP;
    context.rip = 0xffff_f800_1234_5678;
    let mut data = DebuggerData::EMPTY;
    data.loaded_modules = 0x1111;
    data.active_processes = 0x2222;
    let crash = Crash {
        code: 0xe2,
        parameters: [1, 2, 3, 4],
        context: &context,
        build: 26100,
        processor_count: 12,
        tables: 0x10_0000,
        system_time: 77,
        interrupt_time: 88,
        product: 1,
        suites: 0x110,
        debugger_data: (0x3333, &data),
        control_block: &[1; 0xc000],
        process: &[2; PROCESS_LEN],
        thread: &[3; THREAD_LEN + 5],
        stack: Some((STACK_TOP, &[4; 0x9000])),
    };
    let mut dump = Dump::begin(&mut bytes, &crash);
    dump.add_modules(modules.iter().copied());
    bytes
}

#[test]
fn a_dump_leads_to_everything_in_it() {
    let mut entry = [0; MODULE_ENTRY_LEN];
    entry[0x30..0x38].copy_from_slice(&0xffff_c000_0010_0000_u64.to_le_bytes());
    entry[0x98..0xa0].copy_from_slice(&[7, 0, 0, 0, 9, 0, 0, 0]);
    let names = ["one.sys", "second.sys"].map(|name| name.encode_utf16().collect::<Vec<_>>());
    let module = |name| DumpedModule {
        entry: &entry,
        name,
    };
    let bytes = &*dump_with(&[module(&names[0]), module(&names[1])]);
    assert_eq!(&bytes[..8], b"PAGEDU64");
    assert_eq!([word(bytes, 0x20), word(bytes, 0x28)], [0x1111, 0x2222]);
    assert_eq!((half(bytes, 0x34), half(bytes, 0x38)), (12, 0xe2));
    assert_eq!((word(bytes, 0x40), word(bytes, 0x58)), (1, 4));
    assert_eq!((word(bytes, 0x80), half(bytes, 0xf98)), (0x3333, 4));
    assert_eq!(word(bytes, 0x348 + 0xf8), 0xffff_f800_1234_5678);
    let place = |at: usize| half(bytes, 0x2000 + at) as usize;
    assert_eq!(&bytes[place(8)..], b"TRGD");
    for (at, len, value) in [
        (0x1c, 0xc000, 1),
        (0x20, PROCESS_LEN, 2),
        (0x24, THREAD_LEN, 3),
        (0x28, MOST_STACK_LEN, 4),
    ] {
        let part = &bytes[place(at)..];
        assert!(part[..len].iter().all(|&byte| byte == value), "{at:#x}");
        assert_ne!(part[len], value, "{at:#x}");
    }
    assert_eq!(word(bytes, 0x2048), STACK_TOP);
    let data = &bytes[place(0x70)..][..place(0x74)];
    assert_eq!((&data[0x10..0x14], half(data, 0x14)), (&b"KDBG"[..], 0x3a0));
    assert_eq!(place(0x34), 2);
    for (index, name) in names.iter().enumerate() {
        let record = &bytes[place(0x30) + index * 0x90..];
        assert_eq!(word(record, 8 + 0x30), 0xffff_c000_0010_0000);
        assert_eq!((half(record, 0x48), half(record, 0x88)), (7, 9));
        let text = &bytes[half(record, 0) as usize..];
        assert_eq!(half(text, 0) as usize, name.len());
        let letters = text[4..].as_chunks::<2>().0.iter().take(name.len());
        assert!(
            letters
                .map(|pair| u16::from_le_bytes(*pair))
                .eq(name.iter().copied())
        );
    }
    assert_eq!(half(bytes, 0x1038), 0x4ff);
}

#[test]
fn too_many_modules_are_noted_as_left_out() {
    let name: Vec<u16> = "module.sys".encode_utf16().collect();
    let module = DumpedModule {
        entry: &[0; MODULE_ENTRY_LEN],
        name: &name,
    };
    let bytes = &*dump_with(&vec![module; 2000]);
    assert_eq!((half(bytes, 0x2034), half(bytes, 0x2044)), (0, 0x100));
    assert_eq!(half(bytes, 0x1038) & 0x40, 0);
    assert_eq!(&bytes[DUMP_LEN - 4..], b"TRGD");
}
