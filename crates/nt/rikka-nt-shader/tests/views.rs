use rikka_nt_shader::{Adaptation, Interface, Processor, compile};

use crate::instructions;

const ORDERED_VIEW: &[u32] = &[
    0x0000_0050,
    0x0000_003b,
    0x0100_086a,
    0x0402_189c,
    0x0011_e000,
    0x0000_0001,
    0x0000_4444,
    0x0400_2064,
    0x0010_1032,
    0x0000_0000,
    0x0000_0001,
    0x0400_0863,
    0x0010_1012,
    0x0000_0001,
    0x0000_0007,
    0x0300_0065,
    0x0010_20f2,
    0x0000_0000,
    0x0200_0068,
    0x0000_0002,
    0x0500_001c,
    0x0010_00f2,
    0x0000_0000,
    0x0010_1546,
    0x0000_0000,
    0x8900_00a3,
    0x8000_00c2,
    0x0011_1103,
    0x0010_0012,
    0x0000_0001,
    0x0010_0fc6,
    0x0000_0000,
    0x0011_ee46,
    0x0000_0001,
    0x0900_0023,
    0x0010_0012,
    0x0000_0001,
    0x0010_000a,
    0x0000_0001,
    0x0000_4001,
    0x0000_0003,
    0x0010_100a,
    0x0000_0001,
    0x0700_00a4,
    0x0011_e0f2,
    0x0000_0001,
    0x0010_0e46,
    0x0000_0000,
    0x0010_0006,
    0x0000_0001,
    0x0800_0036,
    0x0010_20f2,
    0x0000_0000,
    0x0000_4002,
    0x3f80_0000,
    0x3f80_0000,
    0x3f80_0000,
    0x3f80_0000,
    0x0100_003e,
];
const BYTE_DIFFERENCES: &[u32] = &[
    0x0005_0050,
    0x0000_002e,
    0x0104_086a,
    0x0400_009e,
    0x0011_e000,
    0x0000_0000,
    0x0000_0010,
    0x0200_005f,
    0x0002_0012,
    0x0200_0068,
    0x0000_0001,
    0x0400_009b,
    0x0000_0001,
    0x0000_0001,
    0x0000_0001,
    0x0600_001e,
    0x0010_0012,
    0x0000_0000,
    0x0002_000a,
    0x0000_4001,
    0x10ff_0a03,
    0x0f00_00d5,
    0x0010_00f2,
    0x0000_0000,
    0x0010_0006,
    0x0000_0000,
    0x0000_4002,
    0x0102_0304,
    0x0801_0203,
    0x0708_0102,
    0x0607_0801,
    0x0000_4002,
    0x0000_0001,
    0x0000_0002,
    0x0000_0003,
    0x0000_0004,
    0x0900_00a8,
    0x0011_e0f2,
    0x0000_0000,
    0x0000_4001,
    0x0000_0000,
    0x0000_4001,
    0x0000_0000,
    0x0010_0e46,
    0x0000_0000,
    0x0100_003e,
];

const BIT_FIELD_EXTRACT: u32 = 203;
const RETURN: u32 = 253;
const BEGIN_INTERLOCK: u32 = 5364;
const END_INTERLOCK: u32 = 5365;

fn translate(code: &[u32]) -> Vec<u32> {
    let processor = Processor {
        has_byte_pointers: false,
    };
    let compiled = compile(
        code,
        &Interface::default(),
        &Adaptation::default(),
        processor,
    );
    compiled.expect("shader should translate").spirv
}

#[test]
fn writes_to_an_ordered_view_stay_between_interlocks() {
    const IMAGE_WRITE: u32 = 99;
    let spirv = translate(ORDERED_VIEW);
    let kept = [BEGIN_INTERLOCK, IMAGE_WRITE, END_INTERLOCK, RETURN];
    let order: Vec<u32> = instructions(&spirv)
        .iter()
        .map(|(number, _)| *number)
        .filter(|number| kept.contains(number))
        .collect();
    assert_eq!(order, kept);
}

#[test]
fn byte_differences_look_at_every_byte_of_both_words() {
    const BYTES: usize = 4;
    const WORDS: usize = 2;
    let spirv = translate(BYTE_DIFFERENCES);
    let all = instructions(&spirv);
    let extracts = all
        .iter()
        .filter(|(number, _)| *number == BIT_FIELD_EXTRACT)
        .count();
    assert!(extracts >= BYTES * WORDS, "{extracts} extracts");
}
