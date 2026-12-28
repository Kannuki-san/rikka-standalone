use rikka_arm64::{Context, Cpu, Flow, Op, Stop, decode};

use crate::machine::{Chunk, HALT, Memory, Program};
use crate::samples::{is_left_out, samples};
use crate::state::{self, Random};

const NOTHING: u32 = 0xd503_201f;
/// The registers that keep count of loops and where the memory is.
const COUNTER: u32 = 28;
const BASE: u32 = 27;
const PROGRAMS: usize = 10_000;
const MOST_STEPS: usize = 4000;
const LONGEST: u64 = 60;

type Result = (Cpu, Vec<Chunk>);

fn fields(word: u32) -> [u32; 4] {
    [0, 5, 10, 16].map(|from| word >> from & 31)
}

/// What can be put in any place, with memory only near the base. What is
/// kept for one thread needs instructions that belong together.
fn building_blocks() -> Vec<u32> {
    let is_memory = |word: u32| word >> 25 & 5 == 4;
    let is_excluded = |word: u32| match word >> 24 & 0x3f {
        0b11_1000 | 0b11_1100 => word >> 21 & 1 == 1 && word >> 10 & 3 == 2,
        0b00_1000 => word >> 21 & 1 == 1 || word >> 23 & 1 == 0,
        0b00_1100 | 0b00_1101 | 0b10_1100 => word >> 23 & 1 == 1 && word >> 29 & 1 == 0,
        _ => false,
    };
    samples()
        .filter(|sample| sample.after.is_some() && !is_left_out(sample.word))
        .map(|sample| sample.word)
        .filter(|word| {
            !fields(*word)
                .iter()
                .any(|field| [BASE, COUNTER].contains(field))
        })
        .filter_map(|word| match is_memory(word) {
            true if is_excluded(word) => None,
            true => Some(word & !(31 << 5) | BASE << 5),
            false => Some(word),
        })
        .filter(|word| decode(*word) != Op::Undefined)
        .collect()
}

fn is_float(op: &Op) -> bool {
    let text = format!("{op:?}");
    text.contains("Float")
}

fn holds_nan(value: u128) -> bool {
    let bits = [0, 32, 64, 96].map(|from| (value >> from) as u32);
    let doubles = [value as u64, (value >> 64) as u64];
    bits.into_iter().any(|bits| f32::from_bits(bits).is_nan())
        || doubles
            .into_iter()
            .any(|bits| f64::from_bits(bits).is_nan())
}

/// Runs a program one instruction after the other. Stops where the host may
/// make another number that is none.
fn interpret(program: &mut Program, cpu: &mut Cpu) -> bool {
    for _ in 0..MOST_STEPS {
        let at = Program::index(cpu.pc);
        let op = decode(program.words[at]);
        match unsafe { cpu.execute(&op) } {
            Flow::Next => cpu.pc += 4,
            Flow::Jump(to) => cpu.pc = to,
            Flow::Halt(_) => return true,
            flow => panic!("{:08x} {op:?} ends with {flow:?}", program.words[at]),
        }
        if is_float(&op) && holds_nan(cpu.v[(program.words[at] & 31) as usize]) {
            program.words[at] = NOTHING;
            return false;
        }
    }
    panic!("a program does not end");
}

/// What was seen does not matter once the address is forgotten.
fn forget_unseen(cpu: &mut Cpu) {
    let seen = &mut cpu.exclusive;
    if seen.address == u64::MAX {
        (seen.low, seen.high) = (0, 0);
    }
}

struct Machine {
    memory: Memory,
    original: Vec<u8>,
    program: Program,
}

impl Machine {
    fn begin(&self, seed: u32, at: usize) -> Cpu {
        let mut cpu = state::before(seed, 0);
        cpu.pc = Program::address(at);
        cpu.x[BASE as usize] = cpu.x[Cpu::STACK];
        cpu.x[COUNTER as usize] = 1;
        cpu
    }

    fn interpreted(&mut self, seed: u32, at: usize) -> Result {
        loop {
            let mut cpu = self.begin(seed, at);
            let is_done = interpret(&mut self.program, &mut cpu);
            let changes = self.memory.changes(&self.original);
            if is_done {
                forget_unseen(&mut cpu);
                return (cpu, changes);
            }
        }
    }

    fn translated(&mut self, seed: u32, at: usize) -> Result {
        let translator = self.program.translator();
        let mut context = Context::new();
        context.cpu = self.begin(seed, at);
        let stop = unsafe { translator.run(&mut context) };
        assert_eq!(stop, Stop::Instruction);
        let changes = self.memory.changes(&self.original);
        let mut cpu = context.cpu.clone();
        forget_unseen(&mut cpu);
        (cpu, changes)
    }

    fn differ(&mut self, seed: u32, at: usize) -> Option<(Result, Result)> {
        let wanted = self.interpreted(seed, at);
        let got = self.translated(seed, at);
        (wanted != got).then_some((wanted, got))
    }

    /// Leaves out what is not needed for a difference, and tells the rest.
    fn explain(&mut self, seed: u32, at: usize, len: usize) -> String {
        for index in (at..at + len - 1).rev() {
            let word = std::mem::replace(&mut self.program.words[index], NOTHING);
            let is_loop = matches!(fields(word)[0], COUNTER);
            if is_loop || self.differ(seed, at).is_none() {
                self.program.words[index] = word;
            }
        }
        let Some((wanted, got)) = self.differ(seed, at) else {
            return "it does not always differ".to_owned();
        };
        let words = &self.program.words[at..at + len];
        let ops = words.iter().enumerate();
        let mut lines: Vec<String> = ops
            .filter(|(_, word)| **word != NOTHING)
            .map(|(index, word)| format!("{index}: {word:08x} {:?}", decode(*word)))
            .collect();
        for index in 0..32 {
            if wanted.0.x[index] != got.0.x[index] {
                let (wanted, got) = (wanted.0.x[index], got.0.x[index]);
                lines.push(format!("x{index} is {got:#x}, not {wanted:#x}"));
            }
            if wanted.0.v[index] != got.0.v[index] {
                let (wanted, got) = (wanted.0.v[index], got.0.v[index]);
                lines.push(format!("v{index} is {got:#034x}, not {wanted:#034x}"));
            }
        }
        if wanted.0.flags != got.0.flags {
            lines.push(format!("{:?}, not {:?}", got.0.flags, wanted.0.flags));
        }
        if (wanted.0.pc, wanted.0.fpsr) != (got.0.pc, got.0.fpsr) {
            let (wanted, got) = (&wanted.0, &got.0);
            let text = format!(
                "pc {:#x}, fpsr {:#x}, not {:#x}, {:#x}",
                got.pc, got.fpsr, wanted.pc, wanted.fpsr
            );
            lines.push(text);
        }
        if wanted.0.exclusive != got.0.exclusive {
            lines.push(format!(
                "{:x?}, not {:x?}",
                got.0.exclusive, wanted.0.exclusive
            ));
        }
        if wanted.1 != got.1 {
            lines.push(format!("memory is {:x?}, not {:x?}", got.1, wanted.1));
        }
        lines.join("\n")
    }
}

/// A jump that is only taken sometimes.
fn maybe_jump(random: &mut Random, by: u32) -> u32 {
    let register = random.next() as u32 % 16;
    let kind = random.next() as u32;
    match kind % 4 {
        0 | 1 => 0x5400_0000 | by << 5 | kind >> 8 & 15,
        2 => 0x3400_0000 | (kind >> 8 & 1) << 31 | (kind >> 9 & 1) << 24 | by << 5 | register,
        _ => 0x3600_0000 | (kind >> 8 & 0x1f) << 19 | (kind >> 13 & 1) << 24 | by << 5 | register,
    }
}

fn write_program(random: &mut Random, blocks: &[u32], words: &mut [u32]) -> usize {
    let len = (random.next() % LONGEST) as usize + 1;
    let mut at = 0;
    let mut loop_start = None;
    while at < len {
        let choice = random.next() % 24;
        words[at] = match (choice, loop_start) {
            (0 | 1, _) => {
                let by = random.next() as u32 % 7 + 1;
                maybe_jump(random, by)
            }
            (2, None) => {
                loop_start = Some(at + 1);
                let times = random.next() as u32 % 4 + 1;
                0xd280_0000 | times << 5 | COUNTER
            }
            _ => blocks[random.next() as usize % blocks.len()],
        };
        at += 1;
    }

    words[at..at + 8].fill(NOTHING);
    at += 8;
    if let Some(start) = loop_start {
        words[at] = 0xf100_0400 | COUNTER << 5 | COUNTER;
        let back = (start as i32 - at as i32 - 1) as u32 & 0x7_ffff;
        words[at + 1] = match random.next() % 2 {
            0 => 0x5400_0001 | back << 5,
            _ => 0xb500_0000 | back << 5 | COUNTER,
        };
        at += 2;
    }
    words[at] = HALT;
    at + 1
}

#[test]
fn translated_programs_do_what_interpreted_ones_do() {
    let blocks = building_blocks();
    let memory = Memory::new();
    let mut machine = Machine {
        original: memory.0.to_vec(),
        memory,
        program: Program::new(),
    };
    let mut random = Random(0x6172_6d36_3400);
    let mut at = 0;
    for seed in 0..PROGRAMS as u32 {
        let len = write_program(&mut random, &blocks, &mut machine.program.words[at..]);
        if machine.differ(seed, at).is_some() {
            panic!("program {seed}:\n{}", machine.explain(seed, at, len));
        }
        at = (at + len) % (Program::LEN - 256);
    }
}
