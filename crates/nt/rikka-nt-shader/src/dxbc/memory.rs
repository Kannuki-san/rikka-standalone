use super::Translator;
use super::declare::{Resource, Shared, View};
use super::decode::{Instruction, Operand, Register};
use super::opcode::Opcode;
use crate::Stage;
use crate::emit::memory::{Memory, Spot, step_of};
use crate::emit::textures::Texture;
use crate::emit::values::Kind;
use crate::spirv::{Id, op, storage};
use crate::{Error, Result};

const SCOPE_DEVICE: u32 = 1;
const SCOPE_WORKGROUP: u32 = 2;
const NO_ORDER: u32 = 0;

#[derive(Clone, Copy, Debug)]
struct Words {
    memory: Memory,
    stride: Option<u32>,
}

impl Translator<'_> {
    fn words(&mut self, operand: &Operand) -> Result<Words> {
        let register = operand.number();
        let undeclared = || Error::Undeclared(format!("{:?} {register}", operand.register));
        let resource = match operand.register {
            Register::GroupShared => {
                let Shared { variable, stride } =
                    *self.shared.get(&register).ok_or_else(undeclared)?;
                let memory = Memory {
                    class: storage::WORKGROUP,
                    pointer: variable,
                    start: None,
                    len: None,
                };
                return Ok(Words { memory, stride });
            }
            Register::Resource => self.resources.get(&register),
            _ => self.unordered.get(&register),
        };
        let Resource { place, block, view } = *resource.ok_or_else(undeclared)?;
        let View::Words { stride } = view else {
            return Err(Error::UnsupportedOperand("texture as memory".into()));
        };
        let register = self.register_index(operand)?;
        let memory = self.view_memory(place, block, stride, register)?;
        Ok(Words { memory, stride })
    }

    fn word_at(&mut self, words: Words, mut index: Id) -> Id {
        let whole = self.unsigned(1);
        let Memory {
            class,
            pointer,
            start,
            ..
        } = words.memory;
        if class == storage::WORKGROUP {
            return self.chain(class, whole, pointer, &[index]);
        }
        if let Some(start) = start {
            index = self
                .compute(op::I_ADD, Kind::Unsigned, 1, &[start, index])
                .id;
        }
        let zero = self.number(0);
        let at = self.chain(class, whole, pointer, &[zero, index]);
        self.spread_non_uniform(pointer, at);
        at
    }

    fn spot(
        &mut self,
        words: &Words,
        structure: Option<&Operand>,
        offset: &Operand,
    ) -> Result<Spot> {
        const WORD_LEN: u32 = 4;
        let structure = match (structure, words.stride) {
            (Some(operand), Some(stride)) => {
                Some((self.load(operand, &[0], Kind::Unsigned)?.id, stride))
            }
            _ => None,
        };
        let is_known = offset.register == Register::Immediate;
        Ok(Spot {
            structure,
            offset: self.load(offset, &[0], Kind::Unsigned)?.id,
            step: if is_known {
                step_of(offset.values[usize::from(offset.swizzle[0])])
            } else {
                WORD_LEN
            },
        })
    }

    fn word_index(&mut self, spot: &Spot) -> Id {
        let two = self.number(2);
        let operands = [spot.offset, two];
        let offset = self.compute(op::SHIFT_RIGHT_LOGICAL, Kind::Unsigned, 1, &operands);
        let Some((structure, stride)) = spot.structure else {
            return offset.id;
        };
        let stride = self.number(stride / 4);
        let start = self.compute(op::I_MUL, Kind::Unsigned, 1, &[structure, stride]);
        self.compute(op::I_ADD, Kind::Unsigned, 1, &[start.id, offset.id])
            .id
    }

    fn word_beyond(&mut self, index: Id, by: usize) -> Id {
        if by == 0 {
            return index;
        }
        let by = self.number(by as u32);
        self.compute(op::I_ADD, Kind::Unsigned, 1, &[index, by]).id
    }

    fn load_words(
        &mut self,
        instruction: &Instruction,
        structure: Option<&Operand>,
        offset: &Operand,
        from: &Operand,
    ) -> Result<()> {
        const WORD_LEN: usize = 4;
        let to = &instruction.operands[0];
        let words = self.words(from)?;
        let spot = self.spot(&words, structure, offset)?;
        let wanted: Vec<usize> = to
            .places()
            .into_iter()
            .map(|place| from.swizzle[place].into())
            .collect();
        let ends = (wanted.iter().min(), wanted.iter().max());
        let value = if let (Some(first), Some(last)) = ends
            && self.takes_runs(&words.memory)
        {
            let len = (Kind::Unsigned, last - first + 1);
            let run = self.load_run(&words.memory, &spot, (first * WORD_LEN) as u32, len);
            let wanted: Vec<usize> = wanted.iter().map(|place| place - first).collect();
            self.pick(run, &wanted)
        } else {
            let index = self.word_index(&spot);
            let mut parts = Vec::new();
            for place in wanted {
                let index = self.word_beyond(index, place);
                let at = self.word_at(words, index);
                parts.push(self.load_number(words.memory.class, at, Kind::Unsigned));
            }
            self.join(&parts)
        };
        self.store(to, value, false)
    }

    fn store_words(
        &mut self,
        to: &Operand,
        structure: Option<&Operand>,
        offset: &Operand,
        value: &Operand,
    ) -> Result<()> {
        let words = self.words(to)?;
        let spot = self.spot(&words, structure, offset)?;
        let mut values = [None; 4];
        for place in to.places() {
            values[place] = Some(self.load(value, &[place], Kind::Unsigned)?);
        }
        if self.takes_runs(&words.memory) {
            self.store_runs(&words.memory, &spot, &values);
            return Ok(());
        }
        let index = self.word_index(&spot);
        for (place, value) in values.into_iter().enumerate() {
            if let Some(value) = value {
                let index = self.word_beyond(index, place);
                let at = self.word_at(words, index);
                self.store_number(words.memory.class, at, value);
            }
        }
        Ok(())
    }

    fn unordered_texture(&mut self, operand: &Operand) -> Result<Option<(Id, Texture)>> {
        if operand.register != Register::UnorderedView {
            return Ok(None);
        }
        let resource = self
            .unordered
            .get(&operand.number())
            .ok_or_else(|| Error::Undeclared(format!("u{}", operand.number())))?;
        if matches!(resource.view, View::Words { .. }) {
            return Ok(None);
        }
        self.resource_texture(operand).map(Some)
    }

    fn load_image(&mut self, variable: Id, image: Id) -> Id {
        self.load_descriptor(variable, image)
    }

    fn atomic_place(&mut self, to: &Operand, address: &Operand) -> Result<(Id, Kind, u32)> {
        if let Some((variable, texture)) = self.unordered_texture(to)? {
            let places: Vec<usize> = (0..texture.coordinates()).collect();
            let coordinates = self.load(address, &places, Kind::Unsigned)?;
            let scalar = self.kind(texture.kind, 1);
            let pointer = self.build.kind(op::TYPE_POINTER, &[storage::IMAGE, scalar]);
            let zero = self.number(0);
            let at = self.build.value(
                op::IMAGE_TEXEL_POINTER,
                pointer,
                &[variable, coordinates.id, zero],
            );
            return Ok((at, texture.kind, SCOPE_DEVICE));
        }
        let words = self.words(to)?;
        let spot = if words.stride.is_some() {
            let (structure, offset) = (address.spread(0), address.spread(1));
            self.spot(&words, Some(&structure), &offset)?
        } else {
            self.spot(&words, None, address)?
        };
        let index = self.word_index(&spot);
        let scope = if words.memory.class == storage::WORKGROUP {
            SCOPE_WORKGROUP
        } else {
            SCOPE_DEVICE
        };
        Ok((self.word_at(words, index), Kind::Unsigned, scope))
    }

    fn atomic(
        &mut self,
        opcode: Opcode,
        answer: Option<&Operand>,
        operands: &[Operand],
    ) -> Result<()> {
        let operation = match opcode {
            Opcode::AtomicAnd | Opcode::ImmAtomicAnd => op::ATOMIC_AND,
            Opcode::AtomicOr | Opcode::ImmAtomicOr => op::ATOMIC_OR,
            Opcode::AtomicXor | Opcode::ImmAtomicXor => op::ATOMIC_XOR,
            Opcode::AtomicIadd | Opcode::ImmAtomicIadd => op::ATOMIC_I_ADD,
            Opcode::AtomicImax | Opcode::ImmAtomicImax => op::ATOMIC_S_MAX,
            Opcode::AtomicImin | Opcode::ImmAtomicImin => op::ATOMIC_S_MIN,
            Opcode::AtomicUmax | Opcode::ImmAtomicUmax => op::ATOMIC_U_MAX,
            Opcode::AtomicUmin | Opcode::ImmAtomicUmin => op::ATOMIC_U_MIN,
            Opcode::ImmAtomicExch => op::ATOMIC_EXCHANGE,
            _ => op::ATOMIC_COMPARE_EXCHANGE,
        };
        self.note_change(&operands[0]);
        let (at, kind, scope) = self.atomic_place(&operands[0], &operands[1])?;
        let first = self.load(&operands[2], &[0], kind)?;
        let (scope, order) = (self.number(scope), self.number(NO_ORDER));
        let before = if operation == op::ATOMIC_COMPARE_EXCHANGE {
            let second = self.load(&operands[3], &[0], kind)?;
            self.compute(
                operation,
                kind,
                1,
                &[at, scope, order, order, second.id, first.id],
            )
        } else {
            self.compute(operation, kind, 1, &[at, scope, order, first.id])
        };
        match answer {
            Some(answer) => self.store(answer, before, false),
            None => Ok(()),
        }
    }

    fn count_entry(&mut self, instruction: &Instruction) -> Result<()> {
        let grows = instruction.opcode == Opcode::ImmAtomicAlloc;
        let operand = &instruction.operands[1];
        let (class, counter) = if self.adaptation.roots.is_some() {
            let resource = self.unordered.get(&operand.number()).copied();
            let resource =
                resource.ok_or_else(|| Error::Undeclared(format!("u{}", operand.number())))?;
            let register = self.register_index(operand)?;
            let counter = self.heap_counter(resource.place, register)?;
            (storage::PHYSICAL, counter)
        } else {
            (storage::STORAGE_BUFFER, self.counter(operand.number()))
        };
        let (zero, whole) = (self.number(0), self.unsigned(1));
        let at = self.chain(class, whole, counter, &[zero, zero]);
        let by = self.number(if grows { 1 } else { u32::MAX });
        let (scope, order) = (self.number(SCOPE_DEVICE), self.number(NO_ORDER));
        let mut entry = self.compute(op::ATOMIC_I_ADD, Kind::Unsigned, 1, &[at, scope, order, by]);
        if !grows {
            entry = self.compute(op::I_ADD, Kind::Unsigned, 1, &[entry.id, by]);
        }
        self.store(&instruction.operands[0], entry, false)
    }

    fn synchronize(&mut self, instruction: &Instruction) {
        const WAITS_FOR_GROUP: u32 = 1;
        const SHARED_MEMORY: u32 = 2;
        const VIEWS: u32 = 4;
        const VIEWS_EVERYWHERE: u32 = 8;
        const ACQUIRE_RELEASE: u32 = 0x8;
        const BUFFERS: u32 = 0x40;
        const WORKGROUP_MEMORY: u32 = 0x100;
        const IMAGES: u32 = 0x800;
        let flags = instruction.field(4);
        let mut order = ACQUIRE_RELEASE;
        if flags & SHARED_MEMORY != 0 {
            order |= WORKGROUP_MEMORY;
        }
        if flags & (VIEWS | VIEWS_EVERYWHERE) != 0 {
            order |= BUFFERS | IMAGES;
        }
        if order == ACQUIRE_RELEASE {
            order |= WORKGROUP_MEMORY;
        }
        let scope = if flags & VIEWS_EVERYWHERE != 0 {
            SCOPE_DEVICE
        } else {
            SCOPE_WORKGROUP
        };
        let [group, scope, order] =
            [SCOPE_WORKGROUP, scope, order].map(|number| self.number(number));
        if flags & WAITS_FOR_GROUP != 0 && self.stage == Stage::Compute {
            self.build.emit(op::CONTROL_BARRIER, &[group, scope, order]);
        } else {
            self.build.emit(op::MEMORY_BARRIER, &[scope, order]);
        }
    }

    fn emit_vertex(&mut self, instruction: &Instruction) -> Result<()> {
        let stream = instruction.operands.first().map_or(0, Operand::number);
        let has_streams = self
            .adaptation
            .streams
            .iter()
            .any(|output| output.stream != 0);
        let (emits, cuts) = match instruction.opcode {
            Opcode::Emit | Opcode::EmitStream => (true, false),
            Opcode::Cut | Opcode::CutStream => (false, true),
            _ => (true, true),
        };
        let stream = self.number(stream);
        if emits {
            self.flush_outputs()?;
            if has_streams {
                self.build.emit(op::EMIT_STREAM_VERTEX, &[stream]);
            } else {
                self.build.emit(op::EMIT_VERTEX, &[]);
            }
        }
        if cuts {
            if has_streams {
                self.build.emit(op::END_STREAM_PRIMITIVE, &[stream]);
            } else {
                self.build.emit(op::END_PRIMITIVE, &[]);
            }
        }
        Ok(())
    }

    fn note_change(&mut self, to: &Operand) {
        if to.register == Register::UnorderedView {
            self.changed.insert(to.number());
        }
    }

    pub(super) fn memory(&mut self, instruction: &Instruction) -> Result<bool> {
        let operands = &instruction.operands;
        match instruction.opcode {
            Opcode::LdRaw => self.load_words(instruction, None, &operands[1], &operands[2])?,
            Opcode::LdStructured => {
                self.load_words(instruction, Some(&operands[1]), &operands[2], &operands[3])?;
            }
            Opcode::StoreRaw => {
                self.note_change(&operands[0]);
                self.store_words(&operands[0], None, &operands[1], &operands[2])?;
            }
            Opcode::StoreStructured => {
                self.note_change(&operands[0]);
                self.store_words(&operands[0], Some(&operands[1]), &operands[2], &operands[3])?;
            }
            Opcode::LdUavTyped => {
                let Some((variable, texture)) = self.unordered_texture(&operands[2])? else {
                    return Err(Error::Unsupported("typed load from memory".into()));
                };
                let places: Vec<usize> = (0..texture.coordinates()).collect();
                let at = self.load(&operands[1], &places, Kind::Unsigned)?;
                let image = self.load_image(variable, texture.image);
                let texel = self.compute(op::IMAGE_READ, texture.kind, 4, &[image, at.id]);
                self.store_texel(&operands[0], &operands[2], texel, false)?;
            }
            Opcode::StoreUavTyped => {
                self.note_change(&operands[0]);
                let Some((variable, texture)) = self.unordered_texture(&operands[0])? else {
                    return Err(Error::Unsupported("typed store to memory".into()));
                };
                let places: Vec<usize> = (0..texture.coordinates()).collect();
                let at = self.load(&operands[1], &places, Kind::Unsigned)?;
                let texel = self.load(&operands[2], &[0, 1, 2, 3], texture.kind)?;
                let image = self.load_image(variable, texture.image);
                self.build.emit(op::IMAGE_WRITE, &[image, at.id, texel.id]);
            }
            Opcode::ImmAtomicAlloc | Opcode::ImmAtomicConsume => {
                self.note_change(&operands[1]);
                self.count_entry(instruction)?;
            }
            Opcode::Sync => self.synchronize(instruction),
            Opcode::Emit
            | Opcode::Cut
            | Opcode::Emitthencut
            | Opcode::EmitStream
            | Opcode::CutStream
            | Opcode::EmitthencutStream => self.emit_vertex(instruction)?,
            opcode
                if (Opcode::AtomicAnd as u16..=Opcode::AtomicUmin as u16)
                    .contains(&(opcode as u16)) =>
            {
                self.atomic(opcode, None, operands)?;
            }
            opcode
                if (Opcode::ImmAtomicIadd as u16..=Opcode::ImmAtomicUmin as u16)
                    .contains(&(opcode as u16)) =>
            {
                self.atomic(opcode, Some(&operands[0]), &operands[1..])?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}
