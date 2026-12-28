use super::Translator;
use super::decode::{Instruction, Register};
use super::opcode::Opcode;
use crate::emit::interface::{DepthChange, PixelOutput};
use crate::emit::roots::{Access, Place, RangeKind};
use crate::emit::textures::{FORMAT_UNKNOWN, Texture};
use crate::emit::values::Kind;
use crate::spirv::{Id, capability, op, storage};
use crate::{Binding, Slot, Stage};
use crate::{Error, Result};

const FORMAT_R32_FLOAT: u32 = 3;
const FORMAT_R32_SIGNED: u32 = 24;
const FORMAT_R32_UNSIGNED: u32 = 33;

#[derive(Clone, Copy, Debug)]
pub(super) enum View {
    Texture(Texture),
    Words { stride: Option<u32> },
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Resource {
    pub(super) place: Place,
    pub(super) block: Id,
    pub(super) view: View,
}

impl Resource {
    pub(super) fn binding(&self) -> Binding {
        match self.view {
            View::Texture(texture) => Binding::Typed {
                is_buffer: texture.is_buffer(),
                is_array: texture.is_array,
            },
            View::Words { .. } => Binding::Memory,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Shared {
    pub(super) variable: Id,
    pub(super) stride: Option<u32>,
}

fn has_atomics(register: u32, all: &[Instruction]) -> bool {
    all.iter().any(|instruction| {
        let number = instruction.opcode as u16;
        let is_atomic = (Opcode::AtomicAnd as u16..=Opcode::ImmAtomicUmin as u16).contains(&number);
        is_atomic
            && instruction.operands.iter().any(|operand| {
                operand.register == Register::UnorderedView && operand.number() == register
            })
    })
}

fn returned_kind(returned: u32) -> Kind {
    const SIGNED: u32 = 3;
    const UNSIGNED: u32 = 4;
    match returned & 0xf {
        SIGNED => Kind::Signed,
        UNSIGNED => Kind::Unsigned,
        _ => Kind::Float,
    }
}

impl Translator<'_> {
    fn bind(&mut self, variable: Id, slot: Slot) {
        let set = self.stage.set();
        self.decorate_binding(variable, set, slot.binding());
    }

    fn declare_bound(
        &mut self,
        instruction: &Instruction,
        kind: RangeKind,
        slot: Slot,
        block: Id,
        class: u32,
    ) -> Result<Place> {
        const IS_SHARED: u32 = 1 << 16;
        const IS_ORDERED: u32 = 1 << 17;
        let is_ordered = kind == RangeKind::Change && instruction.control & IS_ORDERED != 0;
        self.has_ordered_views |= is_ordered;
        let access = match kind {
            RangeKind::Change if is_ordered || instruction.control & IS_SHARED != 0 => {
                Access::Shares
            }
            RangeKind::Change => Access::Changes,
            _ => Access::Reads,
        };
        let operand = &instruction.operands[0];
        if self.adaptation.roots.is_none() {
            let variable = self.build.global(block, class);
            self.decorate_access(variable, class, access);
            self.bind(variable, slot);
            return Ok(Place::Variable(variable));
        }
        let (space, register) = if self.has_ranges {
            let space = instruction.rest.last().copied().unwrap_or_default();
            (space, operand.indices.get(1).map_or(0, |index| index.base))
        } else {
            (0, operand.number())
        };
        self.root_place(kind, (space, register), block, class, access)
    }

    fn vector_array(&mut self, len: u32) -> Id {
        let vector = self.float(4);
        let len = self.number(len);
        self.build.kind(op::TYPE_ARRAY, &[vector, len])
    }

    #[allow(clippy::too_many_lines)]
    pub(super) fn declare(&mut self, instruction: &Instruction, all: &[Instruction]) -> Result<()> {
        let first = instruction.rest.first().copied().unwrap_or_default();
        let register = instruction
            .operands
            .first()
            .map_or(0, super::decode::Operand::number);
        match instruction.opcode {
            Opcode::DclTemps => {
                let vector = self.float(4);
                while self.temporaries.len() < first as usize {
                    let variable = self.build.local(vector);
                    self.temporaries.push(variable);
                }
            }
            Opcode::DclIndexableTemp => {
                let len = instruction.rest.get(1).copied().ok_or(Error::Truncated)?;
                let array = self.vector_array(len);
                let variable = self.build.local(array);
                self.indexable.insert(first, variable);
            }
            Opcode::Customdata => self.declare_immediates(instruction),
            Opcode::DclConstantBuffer if !self.constant_buffers.contains_key(&register) => {
                let block = self.constants_block();
                let (kind, slot) = (RangeKind::Constants, Slot::Constants(register));
                let place = self.declare_bound(instruction, kind, slot, block, storage::UNIFORM)?;
                self.constant_buffers.insert(register, place);
            }
            Opcode::DclSampler => {
                let block = self.build.kind(op::TYPE_SAMPLER, &[]);
                let (kind, slot) = (RangeKind::Sampler, Slot::Sampler(register));
                let class = storage::UNIFORM_CONSTANT;
                let place = self.declare_bound(instruction, kind, slot, block, class)?;
                self.samplers.insert(register, place);
            }
            Opcode::DclResource => {
                let texture =
                    self.texture_kind(instruction.field(5), returned_kind(first), None)?;
                let slot = if texture.is_buffer() {
                    Slot::Texels(register)
                } else {
                    Slot::Texture(register)
                };
                let class = storage::UNIFORM_CONSTANT;
                let place =
                    self.declare_bound(instruction, RangeKind::Read, slot, texture.image, class)?;
                let resource = Resource {
                    place,
                    block: texture.image,
                    view: View::Texture(texture),
                };
                self.resources.insert(register, resource);
            }
            Opcode::DclResourceRaw | Opcode::DclResourceStructured => {
                let stride = (instruction.opcode == Opcode::DclResourceStructured).then_some(first);
                let block = self.words_block();
                let (kind, slot) = (RangeKind::Read, Slot::Memory(register));
                let class = storage::STORAGE_BUFFER;
                let place = self.declare_bound(instruction, kind, slot, block, class)?;
                let view = View::Words { stride };
                let resource = Resource { place, block, view };
                self.resources.insert(register, resource);
            }
            Opcode::DclUnorderedAccessViewTyped => {
                let format = if has_atomics(register, all) {
                    match first & 0xf {
                        3 => FORMAT_R32_SIGNED,
                        4 => FORMAT_R32_UNSIGNED,
                        _ => FORMAT_R32_FLOAT,
                    }
                } else {
                    self.build
                        .capability(capability::STORAGE_READ_WITHOUT_FORMAT);
                    self.build
                        .capability(capability::STORAGE_WRITE_WITHOUT_FORMAT);
                    FORMAT_UNKNOWN
                };
                let texture =
                    self.texture_kind(instruction.field(5), returned_kind(first), Some(format))?;
                let slot = if texture.is_buffer() {
                    Slot::OpenTexels(register)
                } else {
                    Slot::OpenTexture(register)
                };
                let class = storage::UNIFORM_CONSTANT;
                let place =
                    self.declare_bound(instruction, RangeKind::Change, slot, texture.image, class)?;
                let resource = Resource {
                    place,
                    block: texture.image,
                    view: View::Texture(texture),
                };
                self.unordered.insert(register, resource);
            }
            Opcode::DclUnorderedAccessViewRaw | Opcode::DclUnorderedAccessViewStructured => {
                const HAS_COUNTER: u32 = 1 << 23;
                let is_structured = instruction.opcode == Opcode::DclUnorderedAccessViewStructured;
                let stride = is_structured.then_some(first);
                let block = self.words_block();
                let (kind, slot) = (RangeKind::Change, Slot::OpenMemory(register));
                let class = storage::STORAGE_BUFFER;
                let place = self.declare_bound(instruction, kind, slot, block, class)?;
                let view = View::Words { stride };
                let resource = Resource { place, block, view };
                self.unordered.insert(register, resource);
                let has_counter = is_structured && instruction.control & HAS_COUNTER != 0;
                if has_counter && self.adaptation.roots.is_none() {
                    self.counter(register);
                }
            }
            Opcode::DclThreadGroupSharedMemoryRaw
            | Opcode::DclThreadGroupSharedMemoryStructured => {
                let is_structured =
                    instruction.opcode == Opcode::DclThreadGroupSharedMemoryStructured;
                let count = instruction.rest.get(1).copied().unwrap_or(1);
                let (stride, len) = if is_structured {
                    (Some(first), first * count)
                } else {
                    (None, first)
                };
                let word = self.unsigned(1);
                let len = self.number(len.div_ceil(4).max(1));
                let array = self.build.kind(op::TYPE_ARRAY, &[word, len]);
                let variable = self.build.global(array, storage::WORKGROUP);
                self.shared.insert(register, Shared { variable, stride });
            }
            Opcode::DclThreadGroup => {
                let [x, y, z] = instruction.rest else {
                    return Err(Error::Truncated);
                };
                self.set_group([*x, *y, *z]);
            }
            _ => self.declare_stage(instruction, first)?,
        }
        Ok(())
    }

    pub(super) fn counter(&mut self, register: u32) -> Id {
        if let Some(known) = self.counters.get(&register) {
            return *known;
        }
        let variable = self.words_buffer(false);
        self.bind(variable, Slot::Counter(register));
        self.counters.insert(register, variable);
        variable
    }

    fn declare_immediates(&mut self, instruction: &Instruction) {
        const IMMEDIATE_CONSTANTS: u32 = 3;
        if instruction.control >> 11 != IMMEDIATE_CONSTANTS || instruction.rest.is_empty() {
            return;
        }
        let vectors: Vec<Id> = instruction
            .rest
            .as_chunks::<4>()
            .0
            .iter()
            .map(|bits| self.constants(Kind::Float, bits).id)
            .collect();
        let array = self.vector_array(vectors.len() as u32);
        let contents = self.build.constant(op::CONSTANT_COMPOSITE, array, &vectors);
        let variable = self.build.global(array, storage::PRIVATE);
        self.build.emit(op::STORE, &[variable, contents]);
        self.immediate_constants = Some(variable);
    }

    fn declare_stage(&mut self, instruction: &Instruction, first: u32) -> Result<()> {
        match instruction.opcode {
            Opcode::DclGlobalFlags => {
                const FORCES_EARLY_TESTS: u32 = 1 << 13;
                if self.stage == Stage::Pixel && instruction.control & FORCES_EARLY_TESTS != 0 {
                    self.test_early();
                }
            }
            Opcode::DclGsInputPrimitive => self.take_primitives(instruction.field(6))?,
            Opcode::DclGsOutputPrimitiveTopology => self.make_primitives(instruction.field(6)),
            Opcode::DclMaxOutputVertexCount => self.limit_vertices(first),
            Opcode::DclGsInstanceCount => self.run_often(first),
            Opcode::DclInputControlPointCount => {
                self.tessellation.input_points = instruction.field(6);
            }
            Opcode::DclOutputControlPointCount => {
                self.tessellation.output_points = instruction.field(6);
                self.limit_vertices(instruction.field(6).max(1));
            }
            Opcode::DclTessDomain => self.set_domain(instruction.field(2)),
            Opcode::DclTessPartitioning => self.set_partitioning(instruction.field(3)),
            Opcode::DclTessOutputPrimitive => self.set_tessellated(instruction.field(3)),
            Opcode::DclOutput => match instruction.operands[0].register {
                Register::Depth => {
                    self.declare_pixel_output(PixelOutput::Depth(DepthChange::Any));
                }
                Register::DepthGreaterEqual => {
                    self.declare_pixel_output(PixelOutput::Depth(DepthChange::Further));
                }
                Register::DepthLessEqual => {
                    self.declare_pixel_output(PixelOutput::Depth(DepthChange::Nearer));
                }
                Register::CoverageOut => self.declare_pixel_output(PixelOutput::Coverage),
                _ => {}
            },
            Opcode::DclInputPs | Opcode::DclInputPsSiv => {
                let register = instruction.operands[0].last_number();
                self.ports
                    .interpolations
                    .insert(register, instruction.field(4));
            }
            _ => {}
        }
        Ok(())
    }
}
