use super::Emitter;
use super::roots::{NOTE_LEN, NOTE_START, Place, RegisterIndex};
use super::values::{Kind, Value};
use crate::Result;
use crate::spirv::{Id, capability, op, storage};

const ALIGNED: u32 = 2;
const WORD_LEN: u32 = 4;
const DESCRIPTOR_STEP: u32 = 16;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Memory {
    pub(crate) class: u32,
    pub(crate) pointer: Id,
    pub(crate) start: Option<Id>,
    pub(crate) len: Option<Id>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Spot {
    pub(crate) structure: Option<(Id, u32)>,
    pub(crate) offset: Id,
    pub(crate) step: u32,
}

pub(crate) fn step_of(number: u32) -> u32 {
    const GREATEST: u32 = 1 << 31;
    if number == 0 {
        GREATEST
    } else {
        1 << number.trailing_zeros()
    }
}

impl Emitter<'_> {
    pub(crate) fn view_memory(
        &mut self,
        place: Place,
        block: Id,
        stride: Option<u32>,
        register: Option<RegisterIndex>,
    ) -> Result<Memory> {
        if let Place::Address { at } = place {
            return Ok(Memory {
                class: storage::PHYSICAL,
                pointer: self.address(at, block),
                start: None,
                len: None,
            });
        }
        let class = storage::STORAGE_BUFFER;
        let (pointer, index) = self.descriptor(place, block, class, register)?;
        let starts_anywhere = stride.is_some_and(|stride| step_of(stride) < DESCRIPTOR_STEP);
        let (start, len) = match index.filter(|_| starts_anywhere) {
            Some(index) => (
                Some(self.note(index, NOTE_START)),
                Some(self.note(index, NOTE_LEN)),
            ),
            None => (None, None),
        };
        Ok(Memory {
            class,
            pointer,
            start,
            len,
        })
    }

    pub(crate) fn takes_runs(&self, memory: &Memory) -> bool {
        self.processor.has_byte_pointers
            && matches!(memory.class, storage::STORAGE_BUFFER | storage::PHYSICAL)
    }

    fn run_at(
        &mut self,
        memory: &Memory,
        spot: &Spot,
        beyond: u32,
        (kind, count): (Kind, usize),
    ) -> (Id, u32) {
        const CHECKS_NUMBERS: u32 = 1;
        const CHECKS_STRUCTURES: u32 = 2;
        self.build.capability(capability::BYTE_POINTERS);
        let mut offset = spot.offset;
        if beyond > 0 {
            let beyond = self.number(beyond);
            offset = self.add(offset, beyond);
        }
        let base_step = if memory.class == storage::PHYSICAL {
            WORD_LEN
        } else {
            DESCRIPTOR_STEP
        };
        let mut step = spot.step.min(step_of(beyond)).min(base_step);
        let (mut index, mut stride) = (self.number(0), 0);
        if let Some((structure, len)) = spot.structure {
            step = step.min(step_of(len));
            if let Some(start) = memory.start {
                let (len, word) = (self.number(len), self.number(WORD_LEN));
                let before = self.compute(op::I_MUL, Kind::Unsigned, 1, &[structure, len]);
                let start = self.compute(op::I_MUL, Kind::Unsigned, 1, &[start, word]);
                let before = self.add(before.id, start.id);
                offset = self.add(before, offset);
                step = step.min(WORD_LEN);
            } else {
                (index, stride) = (structure, len);
            }
        }
        let whole = self.kind(kind, count);
        let pointer = self.build.kind(op::TYPE_POINTER, &[memory.class, whole]);
        let stride_id = self.number(stride);
        let mut operands = vec![memory.pointer, stride_id, index, offset];
        if memory.class == storage::STORAGE_BUFFER {
            operands.push(if stride > 0 {
                CHECKS_STRUCTURES
            } else {
                CHECKS_NUMBERS
            });
        }
        let at = self.build.value(op::BYTE_POINTER, pointer, &operands);
        self.spread_non_uniform(memory.pointer, at);
        (at, step.max(kind.bits() / 8))
    }

    fn add(&mut self, first: Id, second: Id) -> Id {
        self.compute(op::I_ADD, Kind::Unsigned, 1, &[first, second])
            .id
    }

    pub(crate) fn load_run(
        &mut self,
        memory: &Memory,
        spot: &Spot,
        beyond: u32,
        (kind, count): (Kind, usize),
    ) -> Value {
        let (at, step) = self.run_at(memory, spot, beyond, (kind, count));
        self.load_aligned(at, kind, count, step)
    }

    pub(crate) fn store_runs(&mut self, memory: &Memory, spot: &Spot, values: &[Option<Value>]) {
        const LONGEST: usize = 4;
        let mut first = 0;
        for run in values.split(Option::is_none) {
            let run: Vec<Value> = run.iter().flatten().copied().collect();
            let parts = run.first().map_or(1, |one| one.count);
            for (index, some) in run.chunks(LONGEST / parts).enumerate() {
                let all = self.join(some);
                let place = first + index * (LONGEST / parts);
                let beyond = (place * parts) as u32 * (all.kind.bits() / 8);
                let (at, step) = self.run_at(memory, spot, beyond, (all.kind, all.count));
                self.build.emit(op::STORE, &[at, all.id, ALIGNED, step]);
            }
            first += run.len() + 1;
        }
    }

    pub(crate) fn load_aligned(
        &mut self,
        pointer: Id,
        kind: Kind,
        count: usize,
        alignment: u32,
    ) -> Value {
        self.compute(op::LOAD, kind, count, &[pointer, ALIGNED, alignment])
    }

    pub(crate) fn load_number(&mut self, class: u32, pointer: Id, kind: Kind) -> Value {
        if class == storage::PHYSICAL {
            self.load_aligned(pointer, kind, 1, kind.bits() / 8)
        } else {
            self.load_pointer(pointer, kind, 1)
        }
    }

    pub(crate) fn store_number(&mut self, class: u32, pointer: Id, value: Value) {
        if class == storage::PHYSICAL {
            let operands = [pointer, value.id, ALIGNED, value.kind.bits() / 8];
            self.build.emit(op::STORE, &operands);
        } else {
            self.build.emit(op::STORE, &[pointer, value.id]);
        }
    }
}
