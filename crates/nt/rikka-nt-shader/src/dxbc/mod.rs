mod arithmetic;
mod control;
mod declare;
mod decode;
mod memory;
mod opcode;
mod texture;
mod values;

use std::collections::{BTreeMap, BTreeSet};
use std::ops::{Deref, DerefMut};

use crate::emit::Emitter;
use crate::emit::roots::Place;
use crate::spirv::{Id, op};
use crate::{Adaptation, Compiled, Component, Element, Error, Interface, Processor, Result, Stage};
use control::Block;
use declare::{Resource, Shared};
use decode::{Instruction, Program, Register};
use opcode::Opcode;

fn declared_interface(instructions: &[Instruction]) -> Interface {
    let mut interface = Interface::default();
    for instruction in instructions {
        let has_meaning = match instruction.opcode {
            Opcode::DclInput | Opcode::DclInputPs | Opcode::DclOutput => false,
            Opcode::DclInputSgv
            | Opcode::DclInputSiv
            | Opcode::DclInputPsSgv
            | Opcode::DclInputPsSiv
            | Opcode::DclOutputSgv
            | Opcode::DclOutputSiv => true,
            _ => continue,
        };
        let Some(operand) = instruction.operands.first() else {
            continue;
        };
        let elements = match operand.register {
            Register::Input => &mut interface.inputs,
            Register::Output => &mut interface.outputs,
            _ => continue,
        };
        let meaning = instruction.rest.first().copied();
        elements.push(Element {
            system_value: meaning.filter(|_| has_meaning).unwrap_or_default(),
            register: operand.last_number(),
            mask: operand.mask,
            component: Component::Float,
        });
    }
    interface
}

struct Translator<'a> {
    emit: Emitter<'a>,
    temporaries: Vec<Id>,
    indexable: BTreeMap<u32, Id>,
    immediate_constants: Option<Id>,
    constant_buffers: BTreeMap<u32, Place>,
    samplers: BTreeMap<u32, Place>,
    resources: BTreeMap<u32, Resource>,
    unordered: BTreeMap<u32, Resource>,
    changed: BTreeSet<u32>,
    counters: BTreeMap<u32, Id>,
    shared: BTreeMap<u32, Shared>,
    has_ranges: bool,
    has_ordered_views: bool,
    blocks: Vec<Block>,
    returns: Vec<control::Return>,
    is_open: bool,
    phase: control::Phase,
    phases: control::Phases,
}

impl<'a> Deref for Translator<'a> {
    type Target = Emitter<'a>;

    fn deref(&self) -> &Self::Target {
        &self.emit
    }
}

impl DerefMut for Translator<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.emit
    }
}

const FIRST_WITH_RANGES: (u32, u32) = (5, 1);

pub(crate) fn stage_of(code: &[u32]) -> Result<Stage> {
    Stage::from_number(Program::read(code)?.kind)
}

pub(crate) fn compile(
    code: &[u32],
    interface: &Interface,
    adaptation: &Adaptation,
    processor: Processor,
) -> Result<Compiled> {
    let program = Program::read(code)?;
    let stage = Stage::from_number(program.kind)?;
    let instructions = program.instructions()?;
    let declared;
    let interface = if interface.inputs.is_empty() && interface.outputs.is_empty() {
        declared = declared_interface(&instructions);
        &declared
    } else {
        interface
    };
    let mut translator = Translator {
        emit: Emitter::new(stage, interface, adaptation, processor),
        temporaries: Vec::new(),
        indexable: BTreeMap::new(),
        immediate_constants: None,
        constant_buffers: BTreeMap::new(),
        samplers: BTreeMap::new(),
        resources: BTreeMap::new(),
        unordered: BTreeMap::new(),
        changed: BTreeSet::new(),
        counters: BTreeMap::new(),
        shared: BTreeMap::new(),
        has_ranges: program.version >= FIRST_WITH_RANGES,
        has_ordered_views: false,
        blocks: Vec::new(),
        returns: Vec::new(),
        is_open: true,
        phase: control::Phase::Main,
        phases: control::Phases::default(),
    };
    translator.keep_special_numbers();
    translator.run(&instructions)?;
    Ok(translator.finish())
}

impl Translator<'_> {
    fn run(&mut self, instructions: &[Instruction]) -> Result<()> {
        for instruction in instructions {
            self.declare(instruction, instructions)?;
        }
        self.declare_ports()?;
        if self.has_ordered_views {
            self.keep_order();
            self.build.emit(op::BEGIN_INTERLOCK, &[]);
        }
        self.translate_from(0, instructions)?;
        self.finish_phases()
    }

    fn translate_from(&mut self, start: usize, instructions: &[Instruction]) -> Result<()> {
        for (index, instruction) in instructions.iter().enumerate().skip(start) {
            if instruction.opcode == Opcode::Label {
                break;
            }
            if instruction.opcode.is_declaration() || instruction.opcode == Opcode::Customdata {
                continue;
            }
            self.translate(index, instructions)?;
        }
        Ok(())
    }

    fn translate(&mut self, index: usize, all: &[Instruction]) -> Result<()> {
        let instruction = &all[index];
        if self.control(index, all)? {
            return Ok(());
        }
        self.reopen();
        if self.arithmetic(instruction)?
            || self.texture(instruction)?
            || self.memory(instruction)?
        {
            return Ok(());
        }
        Err(Error::Unsupported(format!("{:?}", instruction.opcode)))
    }

    fn finish(self) -> Compiled {
        fn bits<T>(registers: &BTreeMap<u32, T>) -> u64 {
            registers
                .keys()
                .fold(0u64, |bits, register| bits | 1 << register)
        }
        let kinds = |resources: &BTreeMap<u32, Resource>| {
            resources
                .iter()
                .map(|(register, resource)| (*register, resource.binding()))
                .collect()
        };
        Compiled {
            stage: self.stage,
            constant_buffers: bits(&self.constant_buffers) as u32,
            samplers: bits(&self.samplers) as u32,
            resources: kinds(&self.resources),
            unordered: kinds(&self.unordered),
            counters: bits(&self.counters),
            tessellation: self.tessellation,
            shapes: BTreeMap::new(),
            wave_sizes: None,
            changed: self.changed,
            spirv: self.emit.build.finish(self.emit.stage.model()),
        }
    }
}
