use std::sync::Arc;

use rikka_nt_shader::{
    Adaptation, Interface, Processor, RangeKind, RootView, Roots, compile, sets,
};

use crate::instructions;

const DECORATE: u32 = 71;
const BINDING: u32 = 33;
const DESCRIPTOR_SET: u32 = 34;

const CONSTANTS_AT: u32 = 6;

fn shader_that_stores_a_constant() -> Vec<u32> {
    let mut code = vec![0x0005_0050, 0];
    code.extend([0x0100_086a]);
    code.extend([0x0400_0059, 0x0020_8e46, 0, 1]);
    code.extend([0x0400_009e, 0x0011_e000, 0, 16]);
    code.extend([0x0400_009b, 1, 1, 1]);
    code.extend([0x0a00_00a8, 0x0011_e0f2, 0, 0x0000_4001, 0]);
    code.extend([0x0000_4001, 0, 0x0020_8e46, 0, 0]);
    code.extend([0x0100_003e]);
    code[1] = code.len() as u32;
    code
}

fn places(binds_root_constants: bool) -> Vec<(u32, u32)> {
    let view = |kind, at| RootView {
        kind,
        space: 0,
        register: 0,
        at,
    };
    let roots = Roots {
        views: vec![
            view(RangeKind::Change, 0),
            view(RangeKind::Constants, CONSTANTS_AT),
        ],
        ..Roots::default()
    };
    let adaptation = Adaptation {
        roots: Some(Arc::new(roots)),
        ..Adaptation::default()
    };
    let processor = Processor {
        binds_root_constants,
        ..Processor::default()
    };
    let code = shader_that_stores_a_constant();
    let compiled = compile(&code, &Interface::default(), &adaptation, processor);
    let spirv = compiled.expect("shader should translate").spirv;
    let all = instructions(&spirv);
    let told = |variable: u32, what: u32| {
        all.iter().find_map(|(number, operands)| match operands {
            [of, about, value] if *number == DECORATE && (*of, *about) == (variable, what) => {
                Some(*value)
            }
            _ => None,
        })
    };
    { all.iter() }
        .filter(|(number, operands)| *number == DECORATE && operands[1] == DESCRIPTOR_SET)
        .filter_map(|(_, operands)| Some((operands[2], told(operands[0], BINDING)?)))
        .collect()
}

#[test]
fn constants_with_an_address_in_the_root_are_bound_where_the_processor_wants_it() {
    assert_eq!(places(true), [(sets::ROOT_CONSTANTS, CONSTANTS_AT)]);
    assert_eq!(places(false), []);
}
