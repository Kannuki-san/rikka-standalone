use rikka_nt_shader::{Adaptation, Compiled, Interface, Processor, compile};

use crate::instructions;

fn copying_shader(stride: u32) -> Vec<u32> {
    let mut code = vec![0x0005_0050, 0];
    code.extend([0x0100_086a]);
    code.extend([0x0400_00a2, 0x0010_7000, 0, stride]);
    code.extend([0x0400_009e, 0x0011_e000, 0, stride]);
    code.extend([0x0200_005f, 0x0002_0012]);
    code.extend([0x0200_0068, 1]);
    code.extend([0x0400_009b, 64, 1, 1]);
    code.extend([0x0800_00a7, 0x0010_00f2, 0, 0x0002_000a]);
    code.extend([0x0000_4001, 0, 0x0010_7e46, 0]);
    code.extend([0x0800_00a8, 0x0011_e0f2, 0, 0x0002_000a]);
    code.extend([0x0000_4001, 0, 0x0010_0e46, 0]);
    code.extend([0x0100_003e]);
    code[1] = code.len() as u32;
    code
}

const LOAD: u32 = 61;
const STORE: u32 = 62;
const ACCESS_CHAIN: u32 = 65;
const BYTE_POINTER: u32 = 5398;

fn translated(code: &[u32], has_byte_pointers: bool) -> Compiled {
    let processor = Processor {
        has_byte_pointers,
        ..Processor::default()
    };
    let compiled = compile(
        code,
        &Interface::default(),
        &Adaptation::default(),
        processor,
    );
    compiled.expect("shader should translate")
}

fn translate(stride: u32, has_byte_pointers: bool) -> Vec<u32> {
    translated(&copying_shader(stride), has_byte_pointers).spirv
}

fn shader_with_two_open_views(last: &[u32]) -> Vec<u32> {
    let mut code = vec![0x0005_0050, 0];
    code.extend([0x0100_086a]);
    code.extend([0x0300_009d, 0x0011_e000, 0]);
    code.extend([0x0300_009d, 0x0011_e000, 1]);
    code.extend([0x0200_0068, 1]);
    code.extend([0x0400_009b, 1, 1, 1]);
    code.extend([0x0700_00a5, 0x0010_0012, 0, 0x0000_4001, 0, 0x0011_e006, 0]);
    code.extend(last);
    code.extend([0x0100_003e]);
    code[1] = code.len() as u32;
    code
}

#[test]
fn views_a_shader_only_reads_are_not_told_as_changed() {
    let store = [0x0700_00a6, 0x0011_e012, 1, 0x0000_4001, 0, 0x0010_000a, 0];
    let add = [0x0700_00ad, 0x0011_e000, 1, 0x0000_4001, 0, 0x0010_000a, 0];
    let cases: [(&[u32], &[u32]); 3] = [(&[], &[]), (&store, &[1]), (&add, &[1])];
    for (last, changed) in cases {
        let compiled = translated(&shader_with_two_open_views(last), false);
        assert!(compiled.unordered.keys().eq(&[0, 1]));
        assert!(
            compiled.changed.iter().eq(changed),
            "{:?}",
            compiled.changed
        );
    }
}

#[test]
fn structures_are_read_at_once_only_where_the_processor_can() {
    for (has_byte_pointers, pointers) in [(true, 2), (false, 0)] {
        let spirv = translate(16, has_byte_pointers);
        let all = instructions(&spirv);
        let count = |number: u32| all.iter().filter(|(found, _)| *found == number).count();
        assert_eq!(count(BYTE_POINTER), pointers);
        if has_byte_pointers {
            assert_eq!(count(ACCESS_CHAIN), 0);
        } else {
            assert_eq!(count(ACCESS_CHAIN), 8);
        }
    }
}

#[test]
fn alignment_never_exceeds_what_the_stride_allows() {
    for (stride, alignment) in [(16, 16), (24, 8), (20, 4), (64, 16)] {
        let spirv = translate(stride, true);
        let all = instructions(&spirv);
        let pointers: Vec<u32> = all
            .iter()
            .filter(|(number, _)| *number == BYTE_POINTER)
            .map(|(_, operands)| operands[1])
            .collect();
        let told = |(number, operands): &(u32, &[u32])| match *number {
            LOAD if pointers.contains(&operands[2]) => operands.last().copied(),
            STORE if pointers.contains(&operands[0]) => operands.last().copied(),
            _ => None,
        };
        let told: Vec<u32> = all.iter().filter_map(told).collect();
        assert_eq!(told, [alignment; 2], "stride {stride}");
    }
}
