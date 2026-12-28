use rikka_arm64::{Context, Cpu, Flags, Flow, Op, Stop, decode};
use std::collections::BTreeMap;

use crate::machine::{Chunk, HALT, Memory, Program, differ_in_nan};
use crate::state;

/// What a real processor did, for instructions on their own.
const SAMPLES: &[u8] = include_bytes!("data/samples.bin");
const SATURATED: u32 = 1 << 27;
/// Which bits only name registers.
const REGISTERS: u32 = 0x3ff | 0x1f << 16;
/// Signatures of pointers are left as they are.
const SIGNATURES: u32 = 0xdac1_0000;
const MOST_SHOWN: usize = 40;

pub struct Sample {
    pub word: u32,
    pub seed: u32,
    /// Nothing for an instruction the processor does not have.
    pub after: Option<(Cpu, Vec<Chunk>)>,
}

struct Bytes(&'static [u8]);

impl Bytes {
    fn take<const N: usize>(&mut self) -> [u8; N] {
        let (taken, rest) = self.0.split_first_chunk().expect("samples are whole");
        self.0 = rest;
        *taken
    }

    fn byte(&mut self) -> u8 {
        self.take::<1>()[0]
    }
}

/// Whether this processor leaves out something the real one does.
pub fn is_left_out(word: u32) -> bool {
    decode(word) == Op::Undefined || word & 0xffff_0000 == SIGNATURES
}

pub fn samples() -> impl Iterator<Item = Sample> {
    let mut bytes = Bytes(SAMPLES);
    std::iter::from_fn(move || {
        if bytes.0.is_empty() {
            return None;
        }
        let word = u32::from_le_bytes(bytes.take());
        let seed = u32::from_le_bytes(bytes.take());
        let count = bytes.byte();
        let mut after = None;
        if count != u8::MAX {
            let mut cpu = state::before(seed, word);
            let mut chunks = Vec::new();
            for _ in 0..count {
                match bytes.byte() {
                    index @ 0..32 => {
                        cpu.x[usize::from(index)] = u64::from_le_bytes(bytes.take());
                    }
                    index @ 32..64 => {
                        cpu.v[usize::from(index) - 32] = u128::from_le_bytes(bytes.take());
                    }
                    64 => cpu.flags = Flags::from_bits(bytes.byte()),
                    65 => cpu.fpsr = SATURATED,
                    _ => chunks.push(Chunk {
                        offset: u32::from_le_bytes(bytes.take()) as usize,
                        bytes: bytes.take(),
                    }),
                }
            }
            after = Some((cpu, chunks));
        }
        Some(Sample { word, seed, after })
    })
}

#[derive(Default)]
struct Report {
    checked: usize,
    kinds: BTreeMap<u32, (usize, String)>,
}

impl Report {
    fn compare(
        &mut self,
        sample: &Sample,
        expected: &(Cpu, Vec<Chunk>),
        found: &(Cpu, Vec<Chunk>),
        accepts_any_nan: bool,
    ) {
        self.checked += 1;
        let mut lines = Vec::new();
        let (wanted, got) = (&expected.0, &found.0);
        for index in 0..32 {
            if wanted.x[index] != got.x[index] {
                let (wanted, got) = (wanted.x[index], got.x[index]);
                lines.push(format!("x{index} is {got:#x}, not {wanted:#x}"));
            }
        }
        for index in 0..32 {
            let (wanted, got) = (wanted.v[index], got.v[index]);
            if wanted != got && !(accepts_any_nan && differ_in_nan(wanted, got)) {
                lines.push(format!("v{index} is {got:#034x}, not {wanted:#034x}"));
            }
        }
        if wanted.flags != got.flags {
            lines.push(format!("flags are {:?}, not {:?}", got.flags, wanted.flags));
        }
        if wanted.fpsr & SATURATED != got.fpsr & SATURATED {
            lines.push(format!(
                "saturation is {:#x}, not {:#x}",
                got.fpsr, wanted.fpsr
            ));
        }
        if expected.1 != found.1 {
            lines.push(format!("memory is {:x?}, not {:x?}", found.1, expected.1));
        }
        if !lines.is_empty() {
            self.fail(sample, &lines.join("\n    "));
        }
    }

    fn fail(&mut self, sample: &Sample, what: &str) {
        let op = decode(sample.word);
        let before = state::before(sample.seed, sample.word);
        let fields = [0, 5, 10, 16].map(|from| (sample.word >> from & 31) as usize);
        let inputs: Vec<String> = fields[1..]
            .iter()
            .map(|field| {
                let (x, v) = (before.x[*field], before.v[*field]);
                format!("    from {field}: {x:#x} {v:#034x}")
            })
            .collect();
        let text = format!(
            "{:08x} {op:?}\n    {what}\n{}",
            sample.word,
            inputs.join("\n")
        );
        let entry = self.kinds.entry(sample.word & !REGISTERS).or_default();
        entry.0 += 1;
        entry.1 = text;
    }

    fn finish(self) {
        for (count, text) in self.kinds.values().take(MOST_SHOWN) {
            eprintln!("{count} times: {text}");
        }
        assert!(
            self.kinds.is_empty(),
            "{} kinds of instructions differ, out of {} instructions",
            self.kinds.len(),
            self.checked
        );
        assert!(self.checked > 10_000, "only {} were checked", self.checked);
    }
}

#[test]
fn interpreter_does_what_a_processor_does() {
    let mut memory = Memory::new();
    let original = memory.0.to_vec();
    let mut report = Report::default();
    for sample in samples() {
        let op = decode(sample.word);
        let Some(expected) = &sample.after else {
            if op != Op::Undefined {
                report.fail(&sample, "it is defined");
            }
            continue;
        };
        if is_left_out(sample.word) {
            continue;
        }
        let mut cpu = state::before(sample.seed, sample.word);
        let flow = unsafe { cpu.execute(&op) };
        let changes = memory.changes(&original);
        match flow {
            Flow::Next => report.compare(&sample, expected, &(cpu, changes), false),
            flow => report.fail(&sample, &format!("it ends with {flow:?}")),
        }
    }
    report.finish();
}

#[test]
fn translation_does_what_a_processor_does() {
    let mut memory = Memory::new();
    let original = memory.0.to_vec();
    let mut report = Report::default();
    let mut program = Program::new();
    let mut translator = None;
    let samples = samples().filter(|sample| !is_left_out(sample.word));
    for (index, sample) in samples.enumerate() {
        let Some(expected) = &sample.after else {
            continue;
        };
        let at = index * 2 % Program::LEN;
        if at == 0 {
            translator = Some(program.translator());
        }
        program.words[at] = sample.word;
        program.words[at + 1] = HALT;
        let mut context = Context::new();
        context.cpu = state::before(sample.seed, sample.word);
        context.cpu.pc = Program::address(at);
        let translator = translator.as_ref().expect("a translator is there");
        let stop = unsafe { translator.run(&mut context) };
        let changes = memory.changes(&original);
        if stop != Stop::Instruction || context.cpu.pc != Program::address(at + 1) {
            let what = format!("it ends with {stop:?} at {:#x}", context.cpu.pc);
            report.fail(&sample, &what);
            continue;
        }
        report.compare(&sample, expected, &(context.cpu.clone(), changes), true);
    }
    report.finish();
}
