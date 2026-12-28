use std::sync::Arc;

use super::Emitter;
use super::values::{Kind, Value};
use crate::spirv::{Id, capability, decoration, op, storage};
use crate::{Error, Result};

/// The words of the push constants, as many as a root signature may have.
pub const ROOT_WORDS: u32 = 64;

/// The descriptor sets of Direct3D 12.
pub mod sets {
    /// All resources of the heap that is bound, one after the other.
    pub const RESOURCES: u32 = 0;
    /// All samplers of the heap that is bound.
    pub const SAMPLERS: u32 = 1;
    /// The samplers that are part of the root signature.
    pub const FIXED_SAMPLERS: u32 = 4;
    /// Views of the same textures and buffers of texels as whole numbers of
    /// 64 bits, where the notes of others are.
    pub const LONG_TEXELS: u32 = 3;
    /// What the heap has to tell of its resources besides, a [`Note`] each.
    ///
    /// [`Note`]: super::NOTE_WORDS
    pub const NOTES: u32 = 2;
    /// The constants whose address is part of the root arguments, by the word it
    /// starts at, where [`Processor`] says that they are bound.
    ///
    /// [`Processor`]: crate::Processor
    pub const ROOT_CONSTANTS: u32 = 5;
}

/// The bits below the index in the handle of a descriptor.
pub const HANDLE_STEP_BITS: u32 = 5;

/// What the heap notes for each resource: the address of its counter, the
/// word it starts at and how many words it has.
pub const NOTE_WORDS: u32 = 4;
pub(super) const NOTE_START: u32 = 2;
pub(super) const NOTE_LEN: u32 = 3;

/// What a register is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RangeKind {
    Read,
    Change,
    Constants,
    Sampler,
}

/// Constants that are part of the root arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RootConstants {
    pub space: u32,
    pub register: u32,
    /// The word they start at.
    pub at: u32,
    pub count: u32,
}

/// A buffer whose address is part of the root arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RootView {
    pub kind: RangeKind,
    pub space: u32,
    pub register: u32,
    pub at: u32,
}

/// Registers whose descriptors lie in a heap.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RootRange {
    pub kind: RangeKind,
    pub space: u32,
    pub first: u32,
    /// How many there are; `u32::MAX` for no end.
    pub count: u32,
    /// The word with the place of the table in the heap.
    pub at: u32,
    /// Where the range starts in the table.
    pub offset: u32,
}

/// A sampler that is part of the root signature.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RootSampler {
    pub space: u32,
    pub register: u32,
    pub binding: u32,
}

/// The part of a root signature a stage sees.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Roots {
    pub constants: Vec<RootConstants>,
    pub views: Vec<RootView>,
    pub ranges: Vec<RootRange>,
    pub samplers: Vec<RootSampler>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Home {
    Root,
    Record,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Word {
    home: Home,
    at: u32,
}

impl Word {
    fn after(self, count: u32) -> Self {
        Self {
            at: self.at + count,
            ..self
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    Variable(Id),
    Heap {
        array: Id,
        at: Word,
        offset: u32,
        first: u32,
    },
    Direct {
        array: Id,
    },
    Address {
        at: Word,
    },
    Words {
        at: Word,
        count: u32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Access {
    Reads,
    Changes,
    Shares,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct RegisterIndex {
    pub(crate) id: Id,
    pub(crate) varies: bool,
}

impl Roots {
    fn find(&self, kind: RangeKind, space: u32, register: u32) -> Option<Found> {
        let constants = self.constants.iter().find(|constants| {
            kind == RangeKind::Constants
                && (constants.space, constants.register) == (space, register)
        });
        if let Some(constants) = constants {
            return Some(Found::Words {
                at: constants.at,
                count: constants.count,
            });
        }
        let view = self
            .views
            .iter()
            .find(|view| (view.kind, view.space, view.register) == (kind, space, register));
        if let Some(view) = view {
            return Some(Found::Address { at: view.at });
        }
        let sampler = self.samplers.iter().find(|sampler| {
            kind == RangeKind::Sampler && (sampler.space, sampler.register) == (space, register)
        });
        if let Some(sampler) = sampler {
            return Some(Found::Fixed(sampler.binding));
        }
        let range = self.ranges.iter().find(|range| {
            (range.kind, range.space) == (kind, space)
                && register >= range.first
                && register - range.first < range.count
        })?;
        Some(Found::Range {
            at: range.at,
            offset: range.offset,
            first: range.first,
        })
    }
}

enum Found {
    Words { at: u32, count: u32 },
    Address { at: u32 },
    Fixed(u32),
    Range { at: u32, offset: u32, first: u32 },
}

impl Emitter<'_> {
    pub(crate) fn root_place(
        &mut self,
        kind: RangeKind,
        (space, register): (u32, u32),
        block: Id,
        class: u32,
        access: Access,
    ) -> Result<Place> {
        let find = |roots: &Option<Arc<Roots>>, home: Home| {
            let found = roots.as_ref()?.find(kind, space, register)?;
            Some((found, home))
        };
        let (found, home) = find(&self.adaptation.record, Home::Record)
            .or_else(|| find(&self.adaptation.roots, Home::Root))
            .ok_or_else(|| Error::Undeclared(format!("{kind:?} {register} of space {space}")))?;
        let word = |at: u32| Word { home, at };
        Ok(match found {
            Found::Words { at, count } => Place::Words {
                at: word(at),
                count,
            },
            Found::Address { at }
                if kind == RangeKind::Constants
                    && home == Home::Root
                    && self.processor.binds_root_constants =>
            {
                let variable = self.build.global(block, class);
                self.decorate_binding(variable, sets::ROOT_CONSTANTS, at);
                Place::Variable(variable)
            }
            Found::Address { at } => Place::Address { at: word(at) },
            Found::Fixed(binding) => {
                let variable = self.build.global(block, class);
                self.decorate_binding(variable, sets::FIXED_SAMPLERS, binding);
                Place::Variable(variable)
            }
            Found::Range { at, offset, first } => {
                let set = if kind == RangeKind::Sampler {
                    sets::SAMPLERS
                } else {
                    sets::RESOURCES
                };
                Place::Heap {
                    array: self.heap_array(block, class, set, access),
                    at: word(at),
                    offset,
                    first,
                }
            }
        })
    }

    pub(crate) fn decorate_binding(&mut self, variable: Id, set: u32, binding: u32) {
        self.build
            .decorate(variable, decoration::DESCRIPTOR_SET, &[set]);
        self.build
            .decorate(variable, decoration::BINDING, &[binding]);
    }

    pub(crate) fn heap_array(&mut self, block: Id, class: u32, set: u32, access: Access) -> Id {
        if let Some(known) = self.heaps.get(&(block, class, set, access)) {
            return *known;
        }
        self.build.capability(capability::RUNTIME_DESCRIPTOR_ARRAY);
        let array = self.build.kind(op::TYPE_RUNTIME_ARRAY, &[block]);
        let variable = self.build.global(array, class);
        self.decorate_binding(variable, set, 0);
        self.decorate_access(variable, class, access);
        self.heaps.insert((block, class, set, access), variable);
        variable
    }

    pub(crate) fn decorate_access(&mut self, variable: Id, class: u32, access: Access) {
        let decorations: &[u32] = match access {
            Access::Reads if class == storage::STORAGE_BUFFER => {
                &[decoration::NON_WRITABLE, decoration::RESTRICT]
            }
            Access::Reads | Access::Changes => &[],
            Access::Shares => &[decoration::COHERENT],
        };
        for decoration in decorations {
            self.build.decorate(variable, *decoration, &[]);
        }
    }

    fn root_word(&mut self, word: Word, beyond: Option<Id>) -> Id {
        let whole = self.unsigned(1);
        let (variable, class) = match word.home {
            Home::Root => (self.root_words(), storage::PUSH_CONSTANT),
            Home::Record => (self.record_words(), storage::RECORD),
        };
        let mut index = self.number(word.at);
        if let Some(beyond) = beyond {
            index = self
                .compute(op::I_ADD, Kind::Unsigned, 1, &[index, beyond])
                .id;
        }
        let zero = self.number(0);
        let pointer = self.chain(class, whole, variable, &[zero, index]);
        self.load_pointer(pointer, Kind::Unsigned, 1).id
    }

    fn record_words(&mut self) -> Id {
        if let Some(known) = self.record_block {
            return known;
        }
        let block = self.words_block();
        let variable = self.build.global(block, storage::RECORD);
        self.record_block = Some(variable);
        variable
    }

    fn root_words(&mut self) -> Id {
        if let Some(known) = self.root_block {
            return known;
        }
        let (word, len) = (self.unsigned(1), self.number(ROOT_WORDS));
        let array = self.build.fresh_kind(op::TYPE_ARRAY, &[word, len]);
        self.build.decorate(array, decoration::ARRAY_STRIDE, &[4]);
        let block = self.build.fresh_kind(op::TYPE_STRUCT, &[array]);
        self.build.decorate(block, decoration::BLOCK, &[]);
        self.build
            .decorate_member(block, 0, &[decoration::OFFSET, 0]);
        let variable = self.build.global(block, storage::PUSH_CONSTANT);
        self.root_block = Some(variable);
        variable
    }

    fn descriptor_index(
        &mut self,
        (at, offset, first): (Word, u32, u32),
        register: Option<RegisterIndex>,
    ) -> Id {
        let mut base = self.root_word(at, None);
        if at.home == Home::Record {
            let step = self.number(HANDLE_STEP_BITS);
            base = self
                .compute(op::SHIFT_RIGHT_LOGICAL, Kind::Unsigned, 1, &[base, step])
                .id;
        }
        let Some(register) = register else {
            let offset = self.number(offset);
            return self
                .compute(op::I_ADD, Kind::Unsigned, 1, &[base, offset])
                .id;
        };
        let start = self.number(offset.wrapping_sub(first));
        let base = self.compute(op::I_ADD, Kind::Unsigned, 1, &[base, start]);
        self.compute(op::I_ADD, Kind::Unsigned, 1, &[base.id, register.id])
            .id
    }

    pub(crate) fn descriptor(
        &mut self,
        place: Place,
        block: Id,
        class: u32,
        register: Option<RegisterIndex>,
    ) -> Result<(Id, Option<Id>)> {
        match place {
            Place::Variable(variable) => Ok((variable, None)),
            Place::Heap {
                array,
                at,
                offset,
                first,
            } => {
                let index = self.descriptor_index((at, offset, first), register);
                let pointer = self.chain(class, block, array, &[index]);
                if register.is_some_and(|register| register.varies) {
                    self.make_non_uniform(class, pointer);
                }
                Ok((pointer, Some(index)))
            }
            Place::Direct { array } => {
                let register = register.ok_or(Error::Damaged("descriptor index"))?;
                let pointer = self.chain(class, block, array, &[register.id]);
                if register.varies {
                    self.make_non_uniform(class, pointer);
                }
                Ok((pointer, Some(register.id)))
            }
            Place::Address { .. } | Place::Words { .. } => {
                Err(Error::UnsupportedOperand("address as descriptor".into()))
            }
        }
    }

    fn make_non_uniform(&mut self, class: u32, pointer: Id) {
        self.build.capability(capability::NON_UNIFORM);
        let needed: &[u32] = match class {
            storage::UNIFORM => &[capability::UNIFORM_BUFFERS_NON_UNIFORM],
            storage::STORAGE_BUFFER => &[capability::STORAGE_BUFFERS_NON_UNIFORM],
            storage::IMAGE => &[capability::STORAGE_IMAGES_NON_UNIFORM],
            _ => &[
                capability::SAMPLED_IMAGES_NON_UNIFORM,
                capability::STORAGE_IMAGES_NON_UNIFORM,
                capability::UNIFORM_TEXELS_NON_UNIFORM,
                capability::STORAGE_TEXELS_NON_UNIFORM,
            ],
        };
        for capability in needed {
            self.build.capability(*capability);
        }
        self.build.decorate(pointer, decoration::NON_UNIFORM, &[]);
        self.non_uniform.insert(pointer);
    }

    pub(crate) fn spread_non_uniform(&mut self, from: Id, to: Id) {
        if self.non_uniform.contains(&from) && self.non_uniform.insert(to) {
            self.build.decorate(to, decoration::NON_UNIFORM, &[]);
        }
    }

    pub(super) fn address(&mut self, at: Word, block: Id) -> Id {
        let parts = self.address_words(at);
        self.pointer_from(parts, block)
    }

    fn address_words(&mut self, at: Word) -> [Id; 2] {
        [self.root_word(at, None), self.root_word(at.after(1), None)]
    }

    fn pointer_from(&mut self, [low, high]: [Id; 2], block: Id) -> Id {
        self.build.needs_addresses();
        let pair = self.unsigned(2);
        let both = self
            .build
            .value(op::COMPOSITE_CONSTRUCT, pair, &[low, high]);
        let kind = self
            .build
            .kind(op::TYPE_POINTER, &[storage::PHYSICAL, block]);
        self.build.value(op::BITCAST, kind, &[both])
    }

    pub(crate) fn long_texels(
        &mut self,
        place: Place,
        register: Option<RegisterIndex>,
        array: Id,
    ) -> Result<(Place, Option<RegisterIndex>)> {
        if self.processor.notes_long_texels {
            let index = self.place_in_heap(place, register)?;
            let noted = RegisterIndex {
                id: self.note(index, 0),
                varies: register.is_some_and(|register| register.varies),
            };
            return Ok((Place::Direct { array }, Some(noted)));
        }
        Ok(match place {
            Place::Heap {
                at, offset, first, ..
            } => {
                let place = Place::Heap {
                    array,
                    at,
                    offset,
                    first,
                };
                (place, register)
            }
            _ => (Place::Direct { array }, register),
        })
    }

    pub(super) fn note(&mut self, index: Id, word: u32) -> Id {
        let notes = if let Some(notes) = self.notes {
            notes
        } else {
            let notes = self.words_buffer(true);
            self.decorate_binding(notes, sets::NOTES, 0);
            self.notes = Some(notes);
            notes
        };
        let len = self.number(NOTE_WORDS);
        let start = self.compute(op::I_MUL, Kind::Unsigned, 1, &[index, len]);
        let word = self.number(word);
        let at = self.compute(op::I_ADD, Kind::Unsigned, 1, &[start.id, word]);
        let (zero, whole) = (self.number(0), self.unsigned(1));
        let pointer = self.chain(storage::STORAGE_BUFFER, whole, notes, &[zero, at.id]);
        self.load_pointer(pointer, Kind::Unsigned, 1).id
    }

    pub(crate) fn region_note(&mut self, index: Id) -> Value {
        let parts = [NOTE_START, NOTE_LEN].map(|word| Value {
            id: self.note(index, word),
            kind: Kind::Unsigned,
            count: 1,
        });
        self.join(&parts)
    }

    pub(crate) fn heap_counter(
        &mut self,
        place: Place,
        register: Option<RegisterIndex>,
    ) -> Result<Id> {
        let address = self.noted_address(place, register)?;
        let block = self.words_block();
        Ok(self.pointer_from(address, block))
    }

    fn noted_address(&mut self, place: Place, register: Option<RegisterIndex>) -> Result<[Id; 2]> {
        let index = self.place_in_heap(place, register)?;
        Ok([self.note(index, 0), self.note(index, 1)])
    }

    fn place_in_heap(&mut self, place: Place, register: Option<RegisterIndex>) -> Result<Id> {
        Ok(match (place, register) {
            (
                Place::Heap {
                    at, offset, first, ..
                },
                register,
            ) => self.descriptor_index((at, offset, first), register),
            (Place::Direct { .. }, Some(register)) => register.id,
            _ => return Err(Error::UnsupportedOperand("resource without heap".into())),
        })
    }

    pub(crate) fn scene(&mut self, place: Place, register: Option<RegisterIndex>) -> Result<Id> {
        let address = match place {
            Place::Address { at } => self.address_words(at),
            place => self.noted_address(place, register)?,
        };
        let pair = self.unsigned(2);
        let pair = self.build.value(op::COMPOSITE_CONSTRUCT, pair, &address);
        let kind = self.build.kind(op::TYPE_SCENE, &[]);
        Ok(self.build.value(op::SCENE_FROM_ADDRESS, kind, &[pair]))
    }

    pub(crate) fn load_row(
        &mut self,
        place: Place,
        row: (u32, Option<Id>),
        register: Option<RegisterIndex>,
    ) -> Result<Value> {
        const ROW_LEN: u32 = 16;
        if let Place::Words { at, count } = place {
            return Ok(self.load_root_row(row, at, count));
        }
        let block = self.constants_block();
        let vector = self.float(4);
        let (first, beyond) = row;
        let mut row = self.number(first);
        if let Some(beyond) = beyond {
            row = if first == 0 {
                beyond
            } else {
                self.compute(op::I_ADD, Kind::Unsigned, 1, &[beyond, row])
                    .id
            };
        }
        let zero = self.number(0);
        if let Place::Address { at } = place {
            let pointer = self.address(at, block);
            let at = self.chain(storage::PHYSICAL, vector, pointer, &[zero, row]);
            return Ok(self.load_aligned(at, Kind::Float, 4, ROW_LEN));
        }
        let (pointer, _) = self.descriptor(place, block, storage::UNIFORM, register)?;
        let at = self.chain(storage::UNIFORM, vector, pointer, &[zero, row]);
        self.spread_non_uniform(pointer, at);
        Ok(self.load_pointer(at, Kind::Float, 4))
    }

    fn load_root_row(&mut self, (first, beyond): (u32, Option<Id>), at: Word, count: u32) -> Value {
        let mut parts = Vec::new();
        let beyond = beyond.map(|beyond| {
            let four = self.number(4);
            self.compute(op::I_MUL, Kind::Unsigned, 1, &[beyond, four])
                .id
        });
        for place in 0..4 {
            let word = first * 4 + place;
            parts.push(if word < count || beyond.is_some() {
                let id = self.root_word(at.after(word), beyond);
                Value {
                    id,
                    kind: Kind::Unsigned,
                    count: 1,
                }
            } else {
                self.constant(Kind::Unsigned, 1, 0)
            });
        }
        let all = self.join(&parts);
        self.cast(all, Kind::Float)
    }

    pub(crate) fn constants_block(&mut self) -> Id {
        const LEN: u32 = 4096;
        if let Some(known) = self.constants_block {
            return known;
        }
        let vector = self.float(4);
        let len = self.number(LEN);
        let array = self.build.fresh_kind(op::TYPE_ARRAY, &[vector, len]);
        self.build.decorate(array, decoration::ARRAY_STRIDE, &[16]);
        let block = self.build.fresh_kind(op::TYPE_STRUCT, &[array]);
        self.build.decorate(block, decoration::BLOCK, &[]);
        self.build
            .decorate_member(block, 0, &[decoration::OFFSET, 0]);
        self.constants_block = Some(block);
        block
    }

    pub(crate) fn words_block(&mut self) -> Id {
        self.elements_block(Kind::Unsigned)
    }

    pub(crate) fn elements_block(&mut self, kind: Kind) -> Id {
        if let Some(known) = self.element_blocks.get(&kind.bits()) {
            return *known;
        }
        if kind == Kind::Short {
            self.build.capability(capability::STORAGE_16_BIT);
        }
        let element = self.kind(kind, 1);
        let array = self.build.fresh_kind(op::TYPE_RUNTIME_ARRAY, &[element]);
        self.build
            .decorate(array, decoration::ARRAY_STRIDE, &[kind.bits() / 8]);
        let block = self.build.fresh_kind(op::TYPE_STRUCT, &[array]);
        self.build.decorate(block, decoration::BLOCK, &[]);
        self.build
            .decorate_member(block, 0, &[decoration::OFFSET, 0]);
        self.element_blocks.insert(kind.bits(), block);
        block
    }

    pub(crate) fn words_buffer(&mut self, is_read_only: bool) -> Id {
        let block = self.words_block();
        let variable = self.build.global(block, storage::STORAGE_BUFFER);
        if is_read_only {
            self.build.decorate(variable, decoration::NON_WRITABLE, &[]);
        }
        variable
    }

    pub(crate) fn load_descriptor(&mut self, pointer: Id, kind: Id) -> Id {
        let loaded = self.build.value(op::LOAD, kind, &[pointer]);
        self.spread_non_uniform(pointer, loaded);
        loaded
    }
}
