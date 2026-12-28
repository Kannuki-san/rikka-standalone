use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;

use rikka_arm64::{Context, Cpu, Stop};

use crate::machine::{HALT, Program};

/// Calls itself for `x0` less one and less two, and adds both.
const FIBONACCI: &[u32] = &[
    0xf100_081f,
    0x5400_01a3,
    0xa9be_7bfd,
    0x9100_03fd,
    0xa901_53f3,
    0xaa00_03f3,
    0xd100_0400,
    0x97ff_fff9,
    0xaa00_03f4,
    0xd100_0a60,
    0x97ff_fff6,
    0x8b14_0000,
    0xa941_53f3,
    0xa8c2_7bfd,
    0xd65f_03c0,
];
/// Adds one to the number at `x0` in two ways and three to the pair at `x9`,
/// `x1` times. How often the pair was changed is in `x10`.
const COUNT: &[u32] = &[
    0xaa01_03e2,
    0x885f_fc03,
    0x1100_0463,
    0x8804_fc03,
    0x35ff_ffa4,
    0x5280_0025,
    0xb825_0006,
    0xc87f_a127,
    0xb100_0ce7,
    0x9a1f_0108,
    0xc824_a127,
    0x3500_0044,
    0x9100_054a,
    0xf100_0442,
    0x54ff_fe61,
    HALT,
];
/// Puts one in `x0`, jumps over two instructions and puts two in `x1`.
const OVER: &[u32] = &[0x5280_0020, 0x1400_0003, HALT, HALT, 0x5280_0041, HALT];
/// Adds a thousand and all before it by calling the address in `x3`.
const CALLS: &[u32] = &[
    0x1000_00e3,
    0xd280_0000,
    0xd280_7d01,
    0xd63f_0060,
    0xf100_0421,
    0x54ff_ffc1,
    HALT,
    0x8b01_0000,
    0xd65f_03c0,
];

fn load(program: &mut Program, at: usize, words: &[u32]) {
    program.words[at..at + words.len()].copy_from_slice(words);
}

fn at(index: usize) -> Box<Context> {
    let mut context = Context::new();
    context.cpu.pc = Program::address(index);
    context
}

#[test]
fn functions_call_themselves_and_return() {
    const END: usize = 100;
    let mut program = Program::new();
    load(&mut program, 0, FIBONACCI);
    program.words[END] = HALT;
    let translator = program.translator();
    let mut stack = vec![0_u128; 1 << 10];
    let mut context = at(0);
    context.cpu.x[0] = 20;
    context.cpu.x[30] = Program::address(END);
    context.cpu.x[Cpu::STACK] = stack.as_mut_ptr_range().end as u64;
    assert_eq!(unsafe { translator.run(&mut context) }, Stop::Instruction);
    assert_eq!(context.cpu.x[0], 6765);
    assert_eq!(context.cpu.pc, Program::address(END));
}

#[test]
fn functions_are_called_by_address() {
    let mut program = Program::new();
    load(&mut program, 0, CALLS);
    let mut context = at(0);
    unsafe { program.translator().run(&mut context) };
    assert_eq!(context.cpu.x[0], 500_500);
}

#[test]
fn threads_count_together() {
    const THREADS: usize = 4;
    const TIMES: u32 = 50_000;
    #[repr(align(16))]
    struct Pair([u64; 2]);
    let mut program = Program::new();
    load(&mut program, 0, COUNT);
    let translator = Arc::new(program.translator());
    let count = AtomicU32::new(0);
    let mut pair = Pair([u64::MAX - 10, 0]);
    let pair_address = &raw mut pair.0 as u64;
    let changed: u64 = thread::scope(|scope| {
        let threads: Vec<_> = (0..THREADS)
            .map(|_| {
                scope.spawn(|| {
                    let mut context = at(0);
                    context.cpu.x[0] = count.as_ptr() as u64;
                    context.cpu.x[1] = TIMES.into();
                    context.cpu.x[9] = pair_address;
                    unsafe { translator.run(&mut context) };
                    context.cpu.x[10]
                })
            })
            .collect();
        let done = threads.into_iter().map(|thread| thread.join());
        done.map(|changed| changed.expect("a thread ends")).sum()
    });
    assert_eq!(count.load(Ordering::Relaxed), 2 * TIMES * THREADS as u32);
    assert!(changed > 0);
    let expected = u128::from(u64::MAX - 10) + 3 * u128::from(changed);
    let found = u128::from(pair.0[0]) | u128::from(pair.0[1]) << 64;
    assert_eq!(found, expected);
}

#[test]
fn changed_instructions_are_translated_again() {
    let mut program = Program::new();
    load(&mut program, 0, OVER);
    let translator = program.translator();
    let mut context = at(0);
    let mut run = |context: &mut Context| {
        context.cpu.pc = Program::address(0);
        unsafe { translator.run(context) };
        (context.cpu.x[0], context.cpu.x[1])
    };
    assert_eq!(run(&mut context), (1, 2));

    program.words[4] = 0x5280_0061;
    translator.invalidate(Program::address(4)..Program::address(5));
    assert_eq!(run(&mut context), (1, 3));
    program.words[0] = 0x5280_00a0;
    translator.invalidate(Program::address(0)..Program::address(1));
    assert_eq!(run(&mut context), (5, 3));
}

#[test]
fn what_is_no_program_is_left_to_the_caller() {
    let program = Program::new();
    let translator = program.translator();
    let mut context = Context::new();
    context.cpu.pc = 0x1000;
    assert_eq!(unsafe { translator.run(&mut context) }, Stop::Elsewhere);
    assert_eq!(context.cpu.pc, 0x1000);
}
