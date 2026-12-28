use rikka_nt_shader::{Adaptation, Interface, Processor, compile};

use crate::instructions;

const EXECUTION_MODE: u32 = 16;
const CAPABILITY: u32 = 17;
const SPECIAL_NUMBERS: u32 = 4466;
const KEEPS_SPECIAL_NUMBERS: u32 = 4461;

fn empty_kernel() -> Vec<u32> {
    let mut code = vec![0x0005_0050, 0];
    code.extend([0x0100_086a]);
    code.extend([0x0400_009b, 1, 1, 1]);
    code.extend([0x0100_003e]);
    code[1] = code.len() as u32;
    code
}

#[test]
fn infinities_are_kept_where_the_processor_can() {
    for keeps_special_numbers in [true, false] {
        let processor = Processor {
            keeps_special_numbers,
            ..Processor::default()
        };
        let (interface, adaptation) = (Interface::default(), Adaptation::default());
        let compiled = compile(&empty_kernel(), &interface, &adaptation, processor);
        let spirv = compiled.expect("shader should translate").spirv;
        let all = instructions(&spirv);
        let is_able = all.contains(&(CAPABILITY, &[SPECIAL_NUMBERS]));
        let is_told = all.iter().any(|(number, operands)| {
            *number == EXECUTION_MODE && operands[1..] == [KEEPS_SPECIAL_NUMBERS, u32::BITS]
        });
        assert_eq!(
            (is_able, is_told),
            (keeps_special_numbers, keeps_special_numbers)
        );
    }
}
