use super::Lowering;
use super::code::operation;
use super::entry::{Contents, Declared, shape};
use super::module::{Constant, Definition, Operation, Type, TypeId, ValueId};
use crate::emit::RangeKind;
use crate::emit::memory::{Memory, Spot};
use crate::emit::roots::{Access, Place, RegisterIndex};
use crate::emit::textures::{Extras, FORMAT_UNKNOWN, Texture, extra};
use crate::emit::values::{Kind, Value};
use crate::spirv::{Id, capability, op, storage};
use crate::{Error, Result, sets};

const SCOPE_DEVICE: u32 = 1;
const NO_ORDER: u32 = 0;
const STATUS: u32 = 4;

pub(super) mod maker {
    pub(crate) const CREATE: u32 = 57;
    pub(crate) const FOR_LIBRARY: u32 = 160;
    pub(crate) const ANNOTATE: u32 = 216;
    pub(crate) const FROM_BINDING: u32 = 217;
    pub(crate) const FROM_HEAP: u32 = 218;
}

#[derive(Clone, Debug, Default)]
struct Index {
    constant: u32,
    parts: Vec<(ValueId, u32)>,
}

#[derive(Clone, Debug)]
enum Named {
    Register {
        space: u32,
        first: u32,
        index: Index,
    },
    Heap {
        index: Index,
    },
}

#[derive(Clone, Debug)]
pub(super) struct Handle {
    kind: RangeKind,
    named: Named,
    varies: bool,
    pub(super) contents: Contents,
}

const NOTHING: Contents = Contents {
    shape: 0,
    component: 0,
    stride: 0,
    is_coherent: false,
    is_ordered: false,
};

fn range_kind(class: u32) -> RangeKind {
    match class {
        0 => RangeKind::Read,
        1 => RangeKind::Change,
        2 => RangeKind::Constants,
        _ => RangeKind::Sampler,
    }
}

impl Contents {
    fn from_properties([low, high]: [u32; 2]) -> (Self, bool) {
        const IS_WRITABLE: u32 = 1 << 12;
        const IS_ORDERED: u32 = 1 << 13;
        const IS_COHERENT: u32 = 1 << 14;
        let shape = low & 0xff;
        let is_structured = shape == shape::STRUCTURED_BUFFER;
        let contents = Self {
            shape,
            component: if is_structured { 0 } else { high & 0xff },
            stride: if is_structured { high } else { 0 },
            is_coherent: low & IS_COHERENT != 0,
            is_ordered: low & IS_ORDERED != 0,
        };
        (contents, low & IS_WRITABLE != 0)
    }

    fn structure_len(&self) -> Option<u32> {
        (self.shape == shape::STRUCTURED_BUFFER).then_some(self.stride)
    }

    fn is_memory(&self) -> bool {
        matches!(self.shape, shape::RAW_BUFFER | shape::STRUCTURED_BUFFER)
    }

    fn texel_kind(&self) -> Kind {
        match self.component {
            2 | 4 | 6 => Kind::Signed,
            1 | 3 | 5 | 7 => Kind::Unsigned,
            _ => Kind::Float,
        }
    }

    pub(super) fn dimension(&self) -> u32 {
        match self.shape {
            shape::TEXTURE_1D => 2,
            shape::TEXTURE_2D | shape::FEEDBACK_2D => 3,
            shape::TEXTURE_2D_SAMPLES => 4,
            shape::TEXTURE_3D => 5,
            shape::CUBE => 6,
            shape::ARRAY_1D => 7,
            shape::ARRAY_2D | shape::FEEDBACK_ARRAY_2D => 8,
            shape::ARRAY_2D_SAMPLES => 9,
            shape::CUBE_ARRAY => 10,
            shape::TYPED_BUFFER | shape::CONSTANTS_AS_TEXELS => 1,
            shape => shape,
        }
    }
}

impl<'a> Lowering<'a> {
    fn index(&self, value: ValueId) -> Index {
        let mut index = Index::default();
        self.count(&mut index, value, 1);
        index
    }

    fn count(&self, index: &mut Index, value: ValueId, times: u32) {
        match self.constant_number(value) {
            Some(number) => {
                let number = (number as u32).wrapping_mul(times);
                index.constant = index.constant.wrapping_add(number);
            }
            None => index.parts.push((value, times)),
        }
    }

    fn index_id(&mut self, index: &Index) -> Result<Id> {
        let mut sum = None;
        for (value, times) in &index.parts {
            let mut id = self.value(*value)?;
            if *times != 1 {
                let times = self.number(*times);
                id = self.compute(op::I_MUL, Kind::Unsigned, 1, &[id, times]).id;
            }
            sum = Some(sum.map_or(id, |sum| {
                self.compute(op::I_ADD, Kind::Unsigned, 1, &[sum, id]).id
            }));
        }
        let constant = self.number(index.constant);
        Ok(match sum {
            None => constant,
            Some(sum) if index.constant == 0 => sum,
            Some(sum) => {
                self.compute(op::I_ADD, Kind::Unsigned, 1, &[sum, constant])
                    .id
            }
        })
    }

    fn declared_at(&self, address: ValueId) -> Result<(&'a Declared, Index)> {
        let unknown = || Error::UnsupportedOperand("resource".to_owned());
        let function = self.function;
        let element = match &function.values[address as usize].definition {
            Definition::Global(global) => {
                let entry = self.entry;
                let declared = entry
                    .declared
                    .iter()
                    .find(|declared| declared.global == Some(*global))
                    .ok_or_else(unknown)?;
                return Ok((declared, Index::default()));
            }
            Definition::Constant(Constant::Cast(from)) => return self.declared_at(*from),
            Definition::Constant(Constant::Element { base, indices }) => Some((*base, indices)),
            _ => match operation(function, address) {
                Some(Operation::Cast { operand, .. }) => return self.declared_at(*operand),
                Some(Operation::Element { base, indices }) => Some((*base, indices)),
                _ => None,
            },
        };
        let (base, indices) = element.ok_or_else(unknown)?;
        let (declared, mut index) = self.declared_at(base)?;
        let mut kind = match self.module.kind(function.values[base as usize].kind) {
            Type::Pointer { to, .. } => *to,
            _ => return Err(unknown()),
        };
        for at in &indices[1..] {
            let Type::Array { of, .. } = self.module.kind(kind) else {
                break;
            };
            kind = *of;
            self.count(&mut index, *at, self.element_count(kind));
        }
        Ok((declared, index))
    }

    fn element_count(&self, kind: TypeId) -> u32 {
        match self.module.kind(kind) {
            Type::Array { len, of } => len * self.element_count(*of),
            _ => 1,
        }
    }

    fn constant_words<const N: usize>(&self, value: ValueId) -> Result<[u32; N]> {
        match self.constant_of(value) {
            Some(Constant::Null | Constant::Undefined) => Ok([0; N]),
            Some(Constant::Aggregate(parts)) if parts.len() == N => {
                let mut words = [0; N];
                for (word, part) in words.iter_mut().zip(parts) {
                    *word = self.fixed(*part)?;
                }
                Ok(words)
            }
            Some(Constant::Data(parts)) if parts.len() == N => {
                Ok(std::array::from_fn(|index| parts[index] as u32))
            }
            _ => Err(Error::Damaged("constant structure")),
        }
    }

    pub(super) fn handle(&self, value: ValueId) -> Result<Handle> {
        let Some(Operation::Call { arguments, .. }) = operation(self.function, value) else {
            return Err(Error::UnsupportedOperand("handle".to_owned()));
        };
        let is_set = |value: ValueId| Ok::<_, Error>(self.fixed(value)? & 1 != 0);
        match self.fixed(arguments[0])? {
            maker::CREATE => {
                let kind = range_kind(self.fixed(arguments[1])?);
                let id = self.fixed(arguments[2])?;
                let declared = self
                    .entry
                    .declared
                    .iter()
                    .find(|declared| declared.kind == kind && declared.id == id)
                    .ok_or_else(|| Error::Undeclared(format!("{kind:?} {id}")))?;
                Ok(Handle {
                    kind,
                    named: Named::Register {
                        space: declared.space,
                        first: declared.first,
                        index: self.index(arguments[3]),
                    },
                    varies: is_set(arguments[4])?,
                    contents: declared.contents,
                })
            }
            maker::FOR_LIBRARY => {
                let Some(Operation::Load(at)) = operation(self.function, arguments[1]) else {
                    return Err(Error::UnsupportedOperand("resource".to_owned()));
                };
                let (declared, mut index) = self.declared_at(*at)?;
                index.constant = index.constant.wrapping_add(declared.first);
                Ok(Handle {
                    kind: declared.kind,
                    varies: !index.parts.is_empty(),
                    named: Named::Register {
                        space: declared.space,
                        first: declared.first,
                        index,
                    },
                    contents: declared.contents,
                })
            }
            maker::FROM_BINDING => {
                let [first, _last, space, class] = self.constant_words(arguments[1])?;
                Ok(Handle {
                    kind: range_kind(class),
                    named: Named::Register {
                        space,
                        first,
                        index: self.index(arguments[2]),
                    },
                    varies: is_set(arguments[3])?,
                    contents: NOTHING,
                })
            }
            maker::FROM_HEAP => Ok(Handle {
                kind: if is_set(arguments[2])? {
                    RangeKind::Sampler
                } else {
                    RangeKind::Read
                },
                named: Named::Heap {
                    index: self.index(arguments[1]),
                },
                varies: is_set(arguments[3])?,
                contents: NOTHING,
            }),
            maker::ANNOTATE => {
                const CONSTANTS: u32 = 13;
                let mut handle = self.handle(arguments[1])?;
                let words = self.constant_words(arguments[2])?;
                let (contents, is_writable) = Contents::from_properties(words);
                handle.contents = contents;
                if matches!(handle.named, Named::Heap { .. }) && handle.kind != RangeKind::Sampler {
                    handle.kind = match contents.shape {
                        CONSTANTS => RangeKind::Constants,
                        _ if is_writable => RangeKind::Change,
                        _ => RangeKind::Read,
                    };
                }
                Ok(handle)
            }
            number => Err(Error::UnsupportedOperand(format!(
                "handle from operation {number}"
            ))),
        }
    }

    pub(super) fn survey(&mut self) {
        const ATOMIC: u32 = 78;
        const EXCHANGE: u32 = 79;
        const AT_VERTEX: u32 = 137;
        const TEXTURE_LOAD: u32 = 66;
        const BUFFER_UPDATE: u32 = 70;
        let module = self.module;
        let outer = self.function;
        for function in module
            .functions
            .iter()
            .filter(|function| !function.is_declaration)
        {
            self.function = function;
            for instruction in function.blocks.iter().flatten() {
                let Operation::Call {
                    function: called,
                    arguments,
                } = &instruction.operation
                else {
                    continue;
                };
                let Definition::Function(called) = function.values[*called as usize].definition
                else {
                    continue;
                };
                let name = &module.functions[called as usize].name;
                if !name.starts_with("dx.op.") {
                    continue;
                }
                let number = self.fixed(arguments[0]).unwrap_or_default();
                match number {
                    ATOMIC | EXCHANGE if !name.ends_with(".i64") => {
                        if let Ok(handle) = self.handle(arguments[1]) {
                            self.atomics.insert(handle.contents);
                        }
                    }
                    60 | 61 | 64 | 81 | 83..=86 | 255 => self.stage_state.has_derivatives = true,
                    AT_VERTEX => {
                        let read = |index: usize| self.fixed(arguments[index]).ok();
                        if let (Some(id), Some(row)) = (read(1), read(2)) {
                            self.stage_state.per_vertex.insert((id, row));
                        }
                    }
                    _ => {}
                }
                if matches!(
                    number,
                    TEXTURE_LOAD..=BUFFER_UPDATE | ATOMIC | EXCHANGE | 139 | 140
                ) && self
                    .handle(arguments[1])
                    .is_ok_and(|handle| handle.contents.is_ordered)
                {
                    self.stage_state.has_ordered_views = true;
                }
            }
        }
        self.function = outer;
    }

    fn bound(
        &mut self,
        handle: &Handle,
        block: Id,
        class: u32,
    ) -> Result<(Place, Option<RegisterIndex>)> {
        let (Named::Register { index, .. } | Named::Heap { index }) = &handle.named;
        let contents = handle.contents;
        let access = match handle.kind {
            RangeKind::Change if contents.is_coherent || contents.is_ordered => Access::Shares,
            RangeKind::Change => Access::Changes,
            _ => Access::Reads,
        };
        let register = RegisterIndex {
            id: self.index_id(index)?,
            varies: handle.varies,
        };
        let (space, first) = match &handle.named {
            Named::Heap { .. } => {
                let set = if handle.kind == RangeKind::Sampler {
                    sets::SAMPLERS
                } else {
                    sets::RESOURCES
                };
                let array = self.heap_array(block, class, set, access);
                return Ok((Place::Direct { array }, Some(register)));
            }
            Named::Register { space, first, .. } => (*space, *first),
        };
        let first = if index.parts.is_empty() {
            index.constant
        } else {
            first
        };
        let key = (handle.kind as u32, space, first, block);
        let place = match self.stage_state.places.get(&key) {
            Some(known) => *known,
            None => {
                let at = (space, first);
                let place = self.root_place(handle.kind, at, block, class, access)?;
                self.stage_state.places.insert(key, place);
                place
            }
        };
        Ok((place, Some(register)))
    }

    pub(super) fn traced(&mut self, handle: ValueId) -> Result<Id> {
        let handle = self.handle(handle)?;
        let block = self.words_block();
        let (place, register) = self.bound(&handle, block, storage::STORAGE_BUFFER)?;
        self.scene(place, register)
    }

    pub(super) fn constant_row(&mut self, handle: ValueId, row: ValueId) -> Result<Value> {
        let handle = self.handle(handle)?;
        let block = self.constants_block();
        let (place, register) = self.bound(&handle, block, storage::UNIFORM)?;
        let row = match self.constant_number(row) {
            Some(number) => (number as u32, None),
            None => (0, Some(self.value(row)?)),
        };
        self.load_row(place, row, register)
    }

    fn buffer_memory(&mut self, handle: &Handle, element: Kind) -> Result<Memory> {
        let block = self.elements_block(element);
        let class = storage::STORAGE_BUFFER;
        let (place, register) = self.bound(handle, block, class)?;
        self.view_memory(place, block, handle.contents.structure_len(), register)
    }

    fn element_index(&mut self, spot: &Spot, element: Kind) -> Id {
        let len = element.bits() / 8;
        let shift = self.number(len.trailing_zeros());
        let operands = [spot.offset, shift];
        let offset = self.compute(op::SHIFT_RIGHT_LOGICAL, Kind::Unsigned, 1, &operands);
        let Some((structure, structure_len)) = spot.structure else {
            return offset.id;
        };
        let stride = self.number(structure_len / len);
        let start = self.compute(op::I_MUL, Kind::Unsigned, 1, &[structure, stride]);
        self.compute(op::I_ADD, Kind::Unsigned, 1, &[start.id, offset.id])
            .id
    }

    fn element_at(&mut self, memory: &Memory, element: Kind, mut index: Id) -> Id {
        if let Some(start) = memory.start {
            let start = match element.bits() {
                16 => {
                    let one = self.number(1);
                    self.compute(op::SHIFT_LEFT_LOGICAL, Kind::Unsigned, 1, &[start, one])
                        .id
                }
                64 => {
                    let one = self.number(1);
                    self.compute(op::SHIFT_RIGHT_LOGICAL, Kind::Unsigned, 1, &[start, one])
                        .id
                }
                _ => start,
            };
            index = self
                .compute(op::I_ADD, Kind::Unsigned, 1, &[start, index])
                .id;
        }
        let (zero, whole) = (self.number(0), self.kind(element, 1));
        let at = self.chain(memory.class, whole, memory.pointer, &[zero, index]);
        self.spread_non_uniform(memory.pointer, at);
        at
    }

    fn buffer_spot(&mut self, handle: &Handle, index: ValueId, offset: ValueId) -> Result<Spot> {
        let Some(len) = handle.contents.structure_len() else {
            return Ok(Spot {
                structure: None,
                offset: self.value(index)?,
                step: self.known_step(index),
            });
        };
        Ok(Spot {
            structure: Some((self.value(index)?, len)),
            offset: self.value(offset)?,
            step: self.known_step(offset),
        })
    }

    fn elements_of(kind: Kind) -> (Kind, u32) {
        match kind.bits() {
            16 => (Kind::Short, 1),
            64 => (Kind::Unsigned, 2),
            _ => (Kind::Unsigned, 1),
        }
    }

    fn load_memory(
        &mut self,
        handle: &Handle,
        spot: &Spot,
        kind: Kind,
        used: u32,
    ) -> Result<Vec<Option<Id>>> {
        let (element, per_value) = Self::elements_of(kind);
        let memory = self.buffer_memory(handle, element)?;
        let is_used = |part: &u32| used & 1 << part != 0;
        if self.takes_runs(&memory) && per_value == 1 {
            let (first, last) = ((0..4).find(is_used), (0..4).rfind(is_used));
            let (Some(first), Some(last)) = (first, last) else {
                return Ok(vec![None; 4]);
            };
            let count = (last - first + 1) as usize;
            let beyond = first * (element.bits() / 8);
            let run = self.load_run(&memory, spot, beyond, (element, count));
            let run = self.cast(run, kind);
            return Ok((0..4)
                .map(|part| is_used(&part).then(|| self.pick(run, &[(part - first) as usize]).id))
                .collect());
        }
        let mut parts = Vec::new();
        for part in 0..4 {
            if !is_used(&part) {
                parts.push(None);
                continue;
            }
            let first = part * per_value;
            let all = if self.takes_runs(&memory) {
                let beyond = first * (element.bits() / 8);
                self.load_run(&memory, spot, beyond, (element, per_value as usize))
            } else {
                let index = self.element_index(spot, element);
                let mut pieces = Vec::new();
                for piece in first..first + per_value {
                    let at = self.element_beyond(&memory, element, index, piece);
                    pieces.push(self.load_number(memory.class, at, element));
                }
                self.join(&pieces)
            };
            let value = if per_value == 1 {
                self.cast(all, kind)
            } else {
                self.compute(op::BITCAST, kind, 1, &[all.id])
            };
            parts.push(Some(value.id));
        }
        Ok(parts)
    }

    fn element_beyond(&mut self, memory: &Memory, element: Kind, index: Id, beyond: u32) -> Id {
        let beyond = self.number(beyond);
        let index = self.compute(op::I_ADD, Kind::Unsigned, 1, &[index, beyond]);
        self.element_at(memory, element, index.id)
    }

    fn store_memory(
        &mut self,
        handle: &Handle,
        spot: &Spot,
        values: &[ValueId],
        mask: u32,
    ) -> Result<()> {
        let kind = self.kind_of(values[0]);
        let (element, per_value) = Self::elements_of(kind);
        let memory = self.buffer_memory(handle, element)?;
        let mut all = Vec::new();
        for (part, value) in values.iter().enumerate() {
            all.push(if mask & 1 << part == 0 {
                None
            } else {
                let value = self.typed(*value)?;
                Some(if per_value == 1 {
                    self.cast(value, element)
                } else {
                    self.compute(op::BITCAST, element, per_value as usize, &[value.id])
                })
            });
        }
        if self.takes_runs(&memory) {
            self.store_runs(&memory, spot, &all);
            return Ok(());
        }
        let index = self.element_index(spot, element);
        for (part, value) in (0u32..).zip(all) {
            let Some(value) = value else {
                continue;
            };
            for piece in 0..per_value {
                let number = self.pick(value, &[piece as usize]);
                let at = self.element_beyond(&memory, element, index, part * per_value + piece);
                self.store_number(memory.class, at, number);
            }
        }
        Ok(())
    }

    fn texture(&mut self, handle: &Handle) -> Result<(Id, Texture)> {
        const R32_FLOAT: u32 = 3;
        const R32_SIGNED: u32 = 24;
        const R32_UNSIGNED: u32 = 33;
        let contents = handle.contents;
        let kind = contents.texel_kind();
        let format = (handle.kind == RangeKind::Change).then(|| {
            if self.atomics.contains(&contents) {
                match kind {
                    Kind::Signed => R32_SIGNED,
                    Kind::Unsigned => R32_UNSIGNED,
                    _ => R32_FLOAT,
                }
            } else {
                FORMAT_UNKNOWN
            }
        });
        if format == Some(FORMAT_UNKNOWN) {
            self.needs(&[
                capability::STORAGE_READ_WITHOUT_FORMAT,
                capability::STORAGE_WRITE_WITHOUT_FORMAT,
            ]);
        }
        let texture = self.texture_kind(contents.dimension(), kind, format)?;
        let class = storage::UNIFORM_CONSTANT;
        let (pointer, _) = self.bound_descriptor(handle, texture.image, class)?;
        Ok((pointer, texture))
    }

    pub(super) fn bound_descriptor(
        &mut self,
        handle: &Handle,
        block: Id,
        class: u32,
    ) -> Result<(Id, Option<Id>)> {
        let (place, register) = self.bound(handle, block, class)?;
        self.descriptor(place, block, class, register)
    }

    fn long_texture(&mut self, handle: &Handle) -> Result<(Id, Texture)> {
        const R64_UNSIGNED: u32 = 40;
        self.needs(&[capability::INT64_ATOMICS, capability::INT64_IMAGES]);
        let dimension = handle.contents.dimension();
        let texture = self.texture_kind(dimension, Kind::Long, Some(R64_UNSIGNED))?;
        let class = storage::UNIFORM_CONSTANT;
        let (place, register) = self.bound(handle, texture.image, class)?;
        let array = self.heap_array(texture.image, class, sets::LONG_TEXELS, Access::Changes);
        let place = match place {
            Place::Heap {
                at, offset, first, ..
            } => Place::Heap {
                array,
                at,
                offset,
                first,
            },
            _ => Place::Direct { array },
        };
        let (pointer, _) = self.descriptor(place, texture.image, class, register)?;
        Ok((pointer, texture))
    }

    pub(super) fn sampled(&mut self, texture: ValueId, sampler: ValueId) -> Result<(Id, Texture)> {
        let texture = self.handle(texture)?;
        let (pointer, texture) = self.texture(&texture)?;
        let sampler = self.handle(sampler)?;
        let sampler_kind = self.build.kind(op::TYPE_SAMPLER, &[]);
        let class = storage::UNIFORM_CONSTANT;
        let (place, register) = self.bound(&sampler, sampler_kind, class)?;
        let (sampler, _) = self.descriptor(place, sampler_kind, class, register)?;
        let image = self.load_descriptor(pointer, texture.image);
        let sampler = self.load_descriptor(sampler, sampler_kind);
        let both = self.build.kind(op::TYPE_SAMPLED_IMAGE, &[texture.image]);
        let sampled = self.build.value(op::SAMPLED_IMAGE, both, &[image, sampler]);
        self.spread_non_uniform(image, sampled);
        self.spread_non_uniform(sampler, sampled);
        Ok((sampled, texture))
    }

    fn offset(&mut self, texture: &Texture, values: &[ValueId], extras: &mut Extras) -> Result<()> {
        let values = &values[..values.len().min(texture.plain_coordinates())];
        if texture.is_cube() || texture.is_buffer() {
            return Ok(());
        }
        let known: Option<Vec<u32>> = values
            .iter()
            .map(|value| self.constant_number(*value).map(|number| number as u32))
            .collect();
        if let Some(known) = known {
            if known.iter().any(|offset| *offset != 0) {
                let offset = self.constants(Kind::Signed, &known);
                extras.add(extra::CONSTANT_OFFSET, &[offset.id]);
            }
            return Ok(());
        }
        self.needs(&[capability::IMAGE_GATHER_EXTENDED]);
        let offset = self.vector(values)?;
        let offset = self.cast(offset, Kind::Signed);
        extras.add(extra::OFFSET, &[offset.id]);
        Ok(())
    }

    fn look_up(
        &mut self,
        operation: u16,
        texture: &Texture,
        count: usize,
        sources: &[Id],
        result: Option<ValueId>,
    ) {
        let is_checked = result.is_some_and(|result| self.used_parts(result) & 1 << STATUS != 0);
        let Some(sparse) = op::sparse(operation).filter(|_| is_checked && !texture.is_buffer())
        else {
            let texel = self.compute(operation, texture.kind, count, sources);
            self.define_texel(result, texel, None);
            return;
        };
        self.needs(&[capability::SPARSE_RESIDENCY]);
        let (code, texel) = (self.unsigned(1), self.kind(texture.kind, count));
        let pair = self.build.kind(op::TYPE_STRUCT, &[code, texel]);
        let both = self.build.value(sparse, pair, sources);
        let code = self.compute(op::COMPOSITE_EXTRACT, Kind::Unsigned, 1, &[both, 0]);
        let texel = self.compute(op::COMPOSITE_EXTRACT, texture.kind, count, &[both, 1]);
        let is_there = self.compute(op::SPARSE_RESIDENT, Kind::Bool, 1, &[code.id]);
        let (one, zero) = (self.number(1), self.number(0));
        let operands = [is_there.id, one, zero];
        let status = self.compute(op::SELECT, Kind::Unsigned, 1, &operands);
        self.define_texel(result, texel, Some(status.id));
    }

    fn define_texel(&mut self, result: Option<ValueId>, texel: Value, status: Option<Id>) {
        let Some(result) = result else {
            return;
        };
        let used = self.used_parts(result);
        let wanted = self.kind_of_part((result, 0));
        let mut parts = Vec::new();
        for part in 0..4 {
            if used & 1 << part == 0 {
                parts.push(None);
                continue;
            }
            let value = self.pick(texel, &[(part as usize).min(texel.count - 1)]);
            parts.push(Some(self.convert_from_texel(value, wanted).id));
        }
        parts.push((used & 1 << STATUS != 0).then(|| status.unwrap_or_else(|| self.number(1))));
        self.define_parts(result, &parts);
    }

    fn convert_from_texel(&mut self, value: Value, wanted: Kind) -> Value {
        if value.kind.bits() == wanted.bits() {
            return self.cast(value, wanted);
        }
        let operation = match (value.kind, wanted.is_real()) {
            (Kind::Float, _) => op::F_CONVERT,
            (Kind::Signed, _) => op::S_CONVERT,
            _ => op::U_CONVERT,
        };
        self.compute(operation, wanted, value.count, &[value.id])
    }

    fn convert_to_texel(&mut self, value: Value, wanted: Kind) -> Value {
        if value.kind.bits() == wanted.bits() {
            return self.cast(value, wanted);
        }
        let operation = if value.kind.is_real() {
            op::F_CONVERT
        } else if wanted == Kind::Signed {
            op::S_CONVERT
        } else {
            op::U_CONVERT
        };
        self.compute(operation, wanted, value.count, &[value.id])
    }

    pub(super) fn sample(
        &mut self,
        number: u32,
        arguments: &[ValueId],
        result: Option<ValueId>,
    ) -> Result<()> {
        const BIAS: u32 = 61;
        const LEVEL: u32 = 62;
        const GRADIENTS: u32 = 63;
        const COMPARED: u32 = 64;
        const COMPARED_FIRST: u32 = 65;
        const COMPARED_LEVEL: u32 = 224;
        const COMPARED_GRADIENTS: u32 = 254;
        const COMPARED_BIAS: u32 = 255;
        const FIRST_EXTRA: usize = 10;
        let (image, texture) = self.sampled(arguments[1], arguments[2])?;
        let coordinates = self.vector(&arguments[3..3 + texture.coordinates()])?;
        let mut extras = Extras::default();
        let is_compared = matches!(
            number,
            COMPARED | COMPARED_FIRST | COMPARED_LEVEL | COMPARED_GRADIENTS | COMPARED_BIAS
        );
        let first = FIRST_EXTRA + usize::from(is_compared);
        let mut is_explicit = !self.is_pixel() && self.stage != crate::Stage::Compute;
        let mut clamp = None;
        match number {
            BIAS | COMPARED_BIAS => {
                let bias = self.value(arguments[first])?;
                if !is_explicit {
                    extras.add(extra::BIAS, &[bias]);
                }
                clamp = arguments.get(first + 1);
            }
            LEVEL | COMPARED_LEVEL => {
                let level = self.value(arguments[first])?;
                extras.add(extra::LEVEL, &[level]);
                is_explicit = true;
            }
            GRADIENTS | COMPARED_GRADIENTS => {
                let count = texture.plain_coordinates();
                let across = self.vector(&arguments[first..first + count])?;
                let down = self.vector(&arguments[first + 3..first + 3 + count])?;
                extras.add(extra::GRADIENTS, &[across.id, down.id]);
                is_explicit = true;
                clamp = arguments.get(first + 6);
            }
            COMPARED_FIRST => is_explicit = true,
            _ => clamp = arguments.get(first),
        }
        if is_explicit && extras.marks & (extra::LEVEL | extra::GRADIENTS) == 0 {
            let zero = self.real(0.0);
            extras.add(extra::LEVEL, &[zero]);
        }
        self.offset(&texture, &arguments[7..10], &mut extras)?;
        if let Some(clamp) = clamp
            && !self.is_undefined(*clamp)
            && extras.marks & extra::LEVEL == 0
        {
            self.needs(&[capability::MIN_LOD]);
            let clamp = self.value(*clamp)?;
            extras.add(extra::MIN_LEVEL, &[clamp]);
        }
        let mut sources = vec![image, coordinates.id];
        if is_compared {
            sources.push(self.value(arguments[FIRST_EXTRA])?);
        }
        extras.append(&mut sources);
        let (operation, count) = match (is_compared, is_explicit) {
            (false, false) => (op::IMAGE_SAMPLE_IMPLICIT, 4),
            (false, true) => (op::IMAGE_SAMPLE_EXPLICIT, 4),
            (true, false) => (op::IMAGE_SAMPLE_DREF_IMPLICIT, 1),
            (true, true) => (op::IMAGE_SAMPLE_DREF_EXPLICIT, 1),
        };
        self.look_up(operation, &texture, count, &sources, result);
        Ok(())
    }

    pub(super) fn gather(
        &mut self,
        number: u32,
        arguments: &[ValueId],
        result: Option<ValueId>,
    ) -> Result<()> {
        const COMPARED: u32 = 74;
        let (image, texture) = self.sampled(arguments[1], arguments[2])?;
        let coordinates = self.vector(&arguments[3..3 + texture.coordinates()])?;
        let mut extras = Extras::default();
        self.offset(&texture, &arguments[7..9], &mut extras)?;
        let (operation, chosen) = if number == COMPARED {
            (op::IMAGE_DREF_GATHER, self.value(arguments[10])?)
        } else {
            let component = arguments
                .get(9)
                .map_or(Ok(0), |component| self.fixed(*component))?;
            (op::IMAGE_GATHER, self.number(component))
        };
        let mut sources = vec![image, coordinates.id, chosen];
        extras.append(&mut sources);
        self.look_up(operation, &texture, 4, &sources, result);
        Ok(())
    }

    fn whole_coordinates(&mut self, texture: &Texture, values: &[ValueId]) -> Result<Value> {
        let at = self.vector(&values[..texture.coordinates()])?;
        Ok(self.cast(at, Kind::Signed))
    }

    pub(super) fn load_texel(
        &mut self,
        arguments: &[ValueId],
        result: Option<ValueId>,
    ) -> Result<()> {
        let handle = self.handle(arguments[1])?;
        let (pointer, texture) = self.texture(&handle)?;
        let at = self.whole_coordinates(&texture, &arguments[3..6])?;
        let mut extras = Extras::default();
        let has_level = !self.is_undefined(arguments[2]);
        let is_writable = handle.kind == RangeKind::Change;
        if !is_writable && !texture.is_multisampled {
            let level = if has_level {
                self.value(arguments[2])?
            } else {
                self.number(0)
            };
            extras.add(extra::LEVEL, &[level]);
        }
        if !is_writable {
            self.offset(&texture, &arguments[6..9], &mut extras)?;
        }
        if texture.is_multisampled {
            let sample = self.value(arguments[2])?;
            extras.add(extra::SAMPLE, &[sample]);
        }
        let image = self.load_descriptor(pointer, texture.image);
        let mut sources = vec![image, at.id];
        extras.append(&mut sources);
        let operation = if is_writable {
            op::IMAGE_READ
        } else {
            op::IMAGE_FETCH
        };
        self.look_up(operation, &texture, 4, &sources, result);
        Ok(())
    }

    fn write_texel(
        &mut self,
        handle: &Handle,
        at: &[ValueId],
        values: &[ValueId],
        sample: Option<ValueId>,
    ) -> Result<()> {
        let (pointer, texture) = self.texture(handle)?;
        let at = self.whole_coordinates(&texture, at)?;
        let first = values[0];
        let parts = values
            .iter()
            .map(|value| {
                let value = if self.is_undefined(*value) {
                    first
                } else {
                    *value
                };
                self.typed(value)
            })
            .collect::<Result<Vec<_>>>()?;
        let texel = self.join(&parts);
        let texel = self.convert_to_texel(texel, texture.kind);
        let image = self.load_descriptor(pointer, texture.image);
        let mut operands = vec![image, at.id, texel.id];
        let mut extras = Extras::default();
        if texture.is_multisampled {
            let sample = match sample {
                Some(sample) => self.value(sample)?,
                None => self.number(0),
            };
            extras.add(extra::SAMPLE, &[sample]);
        }
        extras.append(&mut operands);
        self.build.emit(op::IMAGE_WRITE, &operands);
        Ok(())
    }

    pub(super) fn store_sample(&mut self, arguments: &[ValueId]) -> Result<()> {
        let handle = self.handle(arguments[1])?;
        let (at, values) = (&arguments[2..5], &arguments[5..9]);
        self.write_texel(&handle, at, values, Some(arguments[10]))
    }

    pub(super) fn store_texel(&mut self, arguments: &[ValueId]) -> Result<()> {
        let handle = self.handle(arguments[1])?;
        self.write_texel(&handle, &arguments[2..5], &arguments[5..9], None)
    }

    pub(super) fn load_buffer(
        &mut self,
        [handle, index, offset]: [ValueId; 3],
        result: Option<ValueId>,
    ) -> Result<()> {
        let handle = self.handle(handle)?;
        let Some(result) = result else {
            return Ok(());
        };
        if handle.contents.is_memory() {
            let used = self.used_parts(result);
            let kind = self.kind_of_part((result, 0));
            let spot = self.buffer_spot(&handle, index, offset)?;
            let mut parts = self.load_memory(&handle, &spot, kind, used)?;
            parts.push((used & 1 << STATUS != 0).then(|| self.number(1)));
            self.define_parts(result, &parts);
            return Ok(());
        }
        let (pointer, texture) = self.texture(&handle)?;
        let at = self.whole_coordinates(&texture, &[index])?;
        let image = self.load_descriptor(pointer, texture.image);
        let operation = if handle.kind == RangeKind::Change {
            op::IMAGE_READ
        } else {
            op::IMAGE_FETCH
        };
        self.look_up(operation, &texture, 4, &[image, at.id], Some(result));
        Ok(())
    }

    pub(super) fn store_buffer(
        &mut self,
        [handle, index, offset]: [ValueId; 3],
        values: &[ValueId],
        mask: u32,
    ) -> Result<()> {
        let handle = self.handle(handle)?;
        if handle.contents.is_memory() {
            let spot = self.buffer_spot(&handle, index, offset)?;
            return self.store_memory(&handle, &spot, values, mask);
        }
        self.write_texel(&handle, &[index], values, None)
    }

    pub(super) fn count_entry(&mut self, handle: ValueId, by: ValueId) -> Result<Id> {
        let handle = self.handle(handle)?;
        let block = self.words_block();
        let (place, register) = self.bound(&handle, block, storage::STORAGE_BUFFER)?;
        let counter = self.heap_counter(place, register)?;
        let (zero, whole) = (self.number(0), self.unsigned(1));
        let at = self.chain(storage::PHYSICAL, whole, counter, &[zero, zero]);
        let grows = self.fixed(by)? as i8 > 0;
        let by = self.number(if grows { 1 } else { u32::MAX });
        let (scope, order) = (self.number(SCOPE_DEVICE), self.number(NO_ORDER));
        let entry = self.compute(op::ATOMIC_I_ADD, Kind::Unsigned, 1, &[at, scope, order, by]);
        Ok(if grows {
            entry.id
        } else {
            self.compute(op::I_ADD, Kind::Unsigned, 1, &[entry.id, by])
                .id
        })
    }

    fn atomic_place(&mut self, handle: ValueId, at: &[ValueId], kind: Kind) -> Result<(Id, Kind)> {
        let handle = self.handle(handle)?;
        if handle.contents.is_memory() {
            if kind == Kind::Long {
                self.needs(&[capability::INT64_ATOMICS]);
            }
            let spot = self.buffer_spot(&handle, at[0], at[1])?;
            let memory = self.buffer_memory(&handle, kind)?;
            let index = self.element_index(&spot, kind);
            return Ok((self.element_at(&memory, kind, index), kind));
        }
        let (pointer, texture) = if kind == Kind::Long {
            self.long_texture(&handle)?
        } else {
            self.texture(&handle)?
        };
        let at = self.whole_coordinates(&texture, at)?;
        let scalar = self.kind(texture.kind, 1);
        let kind = self.build.kind(op::TYPE_POINTER, &[storage::IMAGE, scalar]);
        let zero = self.number(0);
        let place = self
            .build
            .value(op::IMAGE_TEXEL_POINTER, kind, &[pointer, at.id, zero]);
        Ok((place, texture.kind))
    }

    pub(super) fn atomic(&mut self, arguments: &[ValueId]) -> Result<Id> {
        let value = self.typed(arguments[6])?;
        let operation = match self.fixed(arguments[2])? {
            0 => op::ATOMIC_I_ADD,
            1 => op::ATOMIC_AND,
            2 => op::ATOMIC_OR,
            3 => op::ATOMIC_XOR,
            4 => op::ATOMIC_S_MIN,
            5 => op::ATOMIC_S_MAX,
            6 => op::ATOMIC_U_MIN,
            7 => op::ATOMIC_U_MAX,
            _ => op::ATOMIC_EXCHANGE,
        };
        let (at, kind) = self.atomic_place(arguments[1], &arguments[3..6], value.kind)?;
        let wanted = value.kind;
        let value = self.cast(value, kind);
        let (scope, order) = (self.number(SCOPE_DEVICE), self.number(NO_ORDER));
        let before = self.compute(operation, kind, 1, &[at, scope, order, value.id]);
        Ok(self.cast(before, wanted).id)
    }

    pub(super) fn exchange(&mut self, arguments: &[ValueId]) -> Result<Id> {
        let expected = self.typed(arguments[5])?;
        let value = self.typed(arguments[6])?;
        let wanted = value.kind;
        let (at, kind) = self.atomic_place(arguments[1], &arguments[2..5], wanted)?;
        let (expected, value) = (self.cast(expected, kind), self.cast(value, kind));
        let (scope, order) = (self.number(SCOPE_DEVICE), self.number(NO_ORDER));
        let operands = [at, scope, order, order, value.id, expected.id];
        let before = self.compute(op::ATOMIC_COMPARE_EXCHANGE, kind, 1, &operands);
        Ok(self.cast(before, wanted).id)
    }

    pub(super) fn measure(
        &mut self,
        handle: ValueId,
        level: ValueId,
        result: Option<ValueId>,
    ) -> Result<()> {
        const WORD_LEN: u32 = 4;
        let Some(result) = result else {
            return Ok(());
        };
        let handle = self.handle(handle)?;
        let contents = handle.contents;
        if contents.is_memory() {
            let memory = self.buffer_memory(&handle, Kind::Unsigned)?;
            let words = match memory.len {
                Some(len) => len,
                None if memory.class == storage::PHYSICAL => self.number(0),
                None => {
                    self.compute(op::ARRAY_LENGTH, Kind::Unsigned, 1, &[memory.pointer, 0])
                        .id
                }
            };
            let len = self.number(WORD_LEN);
            let bytes = self.compute(op::I_MUL, Kind::Unsigned, 1, &[words, len]);
            let parts = if let Some(len) = contents.structure_len() {
                let stride = self.number(len.max(1));
                let count = self.compute(op::U_DIV, Kind::Unsigned, 1, &[bytes.id, stride]);
                [Some(count.id), Some(stride)]
            } else {
                [Some(bytes.id), None]
            };
            self.define_parts(result, &parts);
            return Ok(());
        }
        self.needs(&[capability::IMAGE_QUERY]);
        let (pointer, texture) = self.texture(&handle)?;
        let image = self.load_descriptor(pointer, texture.image);
        let len = texture.size_len();
        let has_levels =
            handle.kind != RangeKind::Change && !texture.is_multisampled && !texture.is_buffer();
        let (size, last) = if has_levels {
            let level = if self.is_undefined(level) {
                self.number(0)
            } else {
                self.value(level)?
            };
            (
                self.compute(
                    op::IMAGE_QUERY_SIZE_LOD,
                    Kind::Unsigned,
                    len,
                    &[image, level],
                ),
                Some(self.compute(op::IMAGE_QUERY_LEVELS, Kind::Unsigned, 1, &[image])),
            )
        } else {
            let samples = texture
                .is_multisampled
                .then(|| self.compute(op::IMAGE_QUERY_SAMPLES, Kind::Unsigned, 1, &[image]));
            (
                self.compute(op::IMAGE_QUERY_SIZE, Kind::Unsigned, len, &[image]),
                samples,
            )
        };
        let mut parts = Vec::new();
        for place in 0..3 {
            parts.push(Some(if place < len {
                self.pick(size, &[place]).id
            } else {
                self.number(0)
            }));
        }
        parts.push(Some(match last {
            Some(last) => last.id,
            None => self.number(1),
        }));
        self.define_parts(result, &parts);
        Ok(())
    }

    pub(super) fn level_of_detail(&mut self, arguments: &[ValueId]) -> Result<Id> {
        self.needs(&[capability::IMAGE_QUERY]);
        let (image, texture) = self.sampled(arguments[1], arguments[2])?;
        let at = self.vector(&arguments[3..3 + texture.plain_coordinates()])?;
        let levels = self.compute(op::IMAGE_QUERY_LOD, Kind::Float, 2, &[image, at.id]);
        let is_clamped = self.fixed(arguments[6])? & 1 != 0;
        Ok(self.pick(levels, &[usize::from(!is_clamped)]).id)
    }

    pub(super) fn sample_count(&mut self, handle: ValueId) -> Result<Value> {
        self.needs(&[capability::IMAGE_QUERY]);
        let handle = self.handle(handle)?;
        let (pointer, texture) = self.texture(&handle)?;
        let image = self.load_descriptor(pointer, texture.image);
        Ok(self.compute(op::IMAGE_QUERY_SAMPLES, Kind::Unsigned, 1, &[image]))
    }
}
