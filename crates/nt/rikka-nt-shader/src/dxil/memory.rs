use super::Lowering;
use super::code::{Argument, operation};
use super::module::{Constant, Definition, Operation, Type, TypeId, ValueId};
use crate::emit::values::{Kind, Value};
use crate::spirv::{Id, capability, op, storage};
use crate::{Error, Result};

const SCOPE_WORKGROUP: u32 = 2;
const NO_ORDER: u32 = 0;
const SHARED_SPACE: u32 = 3;
const WORD_LEN: u32 = 4;

fn is_shared(class: u32) -> bool {
    matches!(class, storage::WORKGROUP | storage::TASK_PAYLOAD)
}

#[derive(Clone, Debug)]
pub(super) struct Place {
    class: u32,
    pointer: Id,
    pub(super) kind: TypeId,
    variable: Id,
    indices: Vec<Id>,
}

impl Place {
    pub(super) fn whole(class: u32, variable: Id, kind: TypeId) -> Self {
        Self {
            class,
            pointer: variable,
            kind,
            variable,
            indices: Vec::new(),
        }
    }
}

impl Lowering<'_> {
    fn stored_kind(&self, kind: TypeId, is_shared: bool) -> Kind {
        match self.number_kind(kind) {
            Kind::Bool => Kind::Unsigned,
            Kind::Float if is_shared => Kind::Unsigned,
            Kind::Half if is_shared => Kind::Short,
            Kind::Double if is_shared => Kind::Long,
            kind => kind,
        }
    }

    fn is_bytes(&self, kind: TypeId, is_shared: bool) -> bool {
        const BYTE: Type = Type::Integer(8);
        is_shared && *self.module.kind(kind) == BYTE
    }

    pub(super) fn memory_kind(&mut self, kind: TypeId, is_shared: bool) -> Id {
        const LONGEST_VECTOR: u32 = 4;
        let module = self.module;
        match module.kind(kind) {
            Type::Vector { len, of } if (2..=LONGEST_VECTOR).contains(len) => {
                let of = self.memory_kind(*of, is_shared);
                self.build.kind(op::TYPE_VECTOR, &[of, *len])
            }
            Type::Array { len, of } | Type::Vector { len, of } => {
                let len = if self.is_bytes(*of, is_shared) {
                    len.div_ceil(WORD_LEN)
                } else {
                    *len
                };
                let of = self.memory_kind(*of, is_shared);
                let len = self.number(len.max(1));
                self.build.kind(op::TYPE_ARRAY, &[of, len])
            }
            Type::Struct { fields, .. } => {
                let fields: Vec<Id> = fields
                    .iter()
                    .map(|field| self.memory_kind(*field, is_shared))
                    .collect();
                self.build.kind(op::TYPE_STRUCT, &fields)
            }
            _ => {
                let kind = self.stored_kind(kind, is_shared);
                self.kind(kind, 1)
            }
        }
    }

    fn memory_constant(&mut self, kind: TypeId, value: Option<&Constant>) -> Result<Id> {
        let module = self.module;
        let whole = self.memory_kind(kind, false);
        let parts: Vec<Id> = match (module.kind(kind), value) {
            (_, None | Some(Constant::Null | Constant::Undefined)) => {
                return Ok(self.build.constant(op::CONSTANT_NULL, whole, &[]));
            }
            (Type::Array { of, .. } | Type::Vector { of, .. }, Some(Constant::Data(data))) => data
                .iter()
                .map(|bits| {
                    let constant = if self.number_kind(*of).is_real() {
                        Constant::Float(*bits)
                    } else {
                        Constant::Integer(*bits)
                    };
                    let stored = self.stored_kind(*of, false);
                    self.scalar_constant(*of, stored, &constant)
                })
                .collect(),
            (outer, Some(Constant::Aggregate(values))) => values
                .iter()
                .enumerate()
                .map(|(index, value)| {
                    let of = match outer {
                        Type::Array { of, .. } | Type::Vector { of, .. } => *of,
                        Type::Struct { fields, .. } => fields[index],
                        _ => return Err(Error::Damaged("constant")),
                    };
                    let constant = match &module.values[*value as usize].definition {
                        Definition::Constant(constant) => Some(constant),
                        _ => None,
                    };
                    self.memory_constant(of, constant)
                })
                .collect::<Result<_>>()?,
            (_, Some(constant)) => {
                let stored = self.stored_kind(kind, false);
                return Ok(self.scalar_constant(kind, stored, constant));
            }
        };
        Ok(self.build.constant(op::CONSTANT_COMPOSITE, whole, &parts))
    }

    fn global_variable(&mut self, index: u32) -> Result<(u32, Id)> {
        let module = self.module;
        let global = &module.globals[index as usize];
        let is_shared = global.space == SHARED_SPACE;
        let class = if is_shared {
            storage::WORKGROUP
        } else {
            storage::PRIVATE
        };
        if let Some(known) = self.globals.get(&index) {
            return Ok((class, *known));
        }
        let kind = self.memory_kind(global.holds, is_shared);
        let initial = match global.initial {
            Some(value) if !is_shared => {
                let constant = match &module.values[value as usize].definition {
                    Definition::Constant(constant) => Some(constant),
                    _ => None,
                };
                Some(self.memory_constant(global.holds, constant)?)
            }
            _ => None,
        };
        let variable = self.build.global_with(kind, class, initial);
        self.globals.insert(index, variable);
        Ok((class, variable))
    }

    pub(super) fn way(&mut self, address: ValueId) -> Result<Place> {
        let function = self.function;
        let known = &function.values[address as usize];
        let (base, indices) = match &known.definition {
            Definition::Global(index) => {
                let (class, variable) = self.global_variable(*index)?;
                let kind = self.module.globals[*index as usize].holds;
                return Ok(Place::whole(class, variable, kind));
            }
            Definition::Argument(index) => {
                return match self.frame.arguments.get(*index as usize) {
                    Some(Argument::Place(place)) => Ok(place.clone()),
                    _ => Err(Error::UnsupportedOperand("address".to_owned())),
                };
            }
            Definition::Constant(Constant::Element { base, indices }) => (*base, indices.clone()),
            Definition::Constant(Constant::Cast(from)) => return self.way(*from),
            Definition::Instruction { .. } => match operation(function, address) {
                Some(Operation::Allocate(kind)) => {
                    let variable = self
                        .frame
                        .allocated
                        .get(&address)
                        .copied()
                        .ok_or(Error::Damaged("allocation"))?;
                    return Ok(Place::whole(storage::FUNCTION, variable, *kind));
                }
                Some(Operation::Cast { operand, .. }) => return self.way(*operand),
                Some(Operation::Element { base, indices }) => (*base, indices.clone()),
                Some(Operation::Call { .. }) => {
                    return self
                        .payload_place(address)?
                        .ok_or_else(|| Error::UnsupportedOperand("address".to_owned()));
                }
                _ => return Err(Error::UnsupportedOperand("address".to_owned())),
            },
            _ => return Err(Error::UnsupportedOperand("address".to_owned())),
        };
        let mut place = self.way(base)?;
        if self.constant_number(indices[0]) != Some(0) {
            let Some(last) = place.indices.pop() else {
                return Err(Error::UnsupportedOperand("address".to_owned()));
            };
            let beyond = self.index_of(indices[0], place.kind, place.class)?;
            let index = self.compute(op::I_ADD, Kind::Unsigned, 1, &[last, beyond]);
            place.indices.push(index.id);
        }
        let mut kind = place.kind;
        for index in &indices[1..] {
            kind = match self.module.kind(kind) {
                Type::Array { of, .. } | Type::Vector { of, .. } => *of,
                Type::Struct { fields, .. } => {
                    let field = self.fixed(*index)?;
                    *fields
                        .get(field as usize)
                        .ok_or(Error::Damaged("address"))?
                }
                _ => return Err(Error::Damaged("address")),
            };
            let id = self.index_of(*index, kind, place.class)?;
            place.indices.push(id);
        }
        place.kind = kind;
        Ok(place)
    }

    fn index_of(&mut self, index: ValueId, kind: TypeId, class: u32) -> Result<Id> {
        if !self.is_bytes(kind, is_shared(class)) {
            return self.value(index);
        }
        if let Some(byte) = self.constant_number(index) {
            return Ok(self.number(byte as u32 / WORD_LEN));
        }
        let (byte, shift) = (self.value(index)?, self.number(WORD_LEN.trailing_zeros()));
        let word = self.compute(op::SHIFT_RIGHT_LOGICAL, Kind::Unsigned, 1, &[byte, shift]);
        Ok(word.id)
    }

    fn place(&mut self, address: ValueId) -> Result<Place> {
        let mut place = self.way(address)?;
        while let Type::Array { of, .. } | Type::Vector { of, .. } = self.module.kind(place.kind) {
            place.kind = *of;
            let zero = self.number(0);
            place.indices.push(zero);
        }
        self.follow(&mut place);
        Ok(place)
    }

    fn follow(&mut self, place: &mut Place) -> Id {
        let is_shared = is_shared(place.class);
        let kind = self.memory_kind(place.kind, is_shared);
        if !place.indices.is_empty() {
            place.pointer = self.chain(place.class, kind, place.variable, &place.indices);
        }
        kind
    }

    fn places(&mut self, address: ValueId) -> Result<Vec<Place>> {
        let whole = self.way(address)?;
        let Type::Vector { len, of } = *self.module.kind(whole.kind) else {
            return Ok(vec![self.place(address)?]);
        };
        let mut places = Vec::new();
        for index in 0..len {
            let mut place = whole.clone();
            place.kind = of;
            place.indices.push(self.number(index));
            self.follow(&mut place);
            places.push(place);
        }
        Ok(places)
    }

    pub(super) fn load_whole(&mut self, address: ValueId) -> Result<(Id, Id)> {
        let mut place = self.way(address)?;
        let kind = self.follow(&mut place);
        Ok((self.build.value(op::LOAD, kind, &[place.pointer]), kind))
    }

    pub(super) fn copy_place(&mut self, from: &Place, to: &Place) {
        let (mut from, mut to) = (from.clone(), to.clone());
        if is_shared(from.class) == is_shared(to.class) {
            let kind = self.follow(&mut from);
            self.follow(&mut to);
            let value = self.build.value(op::LOAD, kind, &[from.pointer]);
            self.build.emit(op::STORE, &[to.pointer, value]);
            return;
        }
        let module = self.module;
        let parts: Vec<TypeId> = match module.kind(from.kind) {
            Type::Array { len, of } | Type::Vector { len, of } => vec![*of; *len as usize],
            Type::Struct { fields, .. } => fields.clone(),
            _ => {
                self.follow(&mut from);
                self.follow(&mut to);
                let stored = self.stored_kind(from.kind, is_shared(from.class));
                let value = self.load_pointer(from.pointer, stored, 1);
                let wanted = self.stored_kind(to.kind, is_shared(to.class));
                let value = self.as_kind(value, wanted);
                self.build.emit(op::STORE, &[to.pointer, value.id]);
                return;
            }
        };
        for (index, kind) in (0u32..).zip(parts) {
            let index = self.number(index);
            let [from, to] = [&from, &to].map(|place| {
                let mut part = place.clone();
                part.kind = kind;
                part.indices.push(index);
                part
            });
            self.copy_place(&from, &to);
        }
    }

    pub(super) fn store_whole(&mut self, address: ValueId, value: Id) -> Result<()> {
        let mut place = self.way(address)?;
        self.follow(&mut place);
        self.build.emit(op::STORE, &[place.pointer, value]);
        Ok(())
    }

    fn as_kind(&mut self, value: Value, kind: Kind) -> Value {
        if value.kind == Kind::Bool && kind != Kind::Bool {
            let (one, zero) = (self.wide_constant(kind, 1), self.wide_constant(kind, 0));
            return self.compute(op::SELECT, kind, 1, &[value.id, one, zero]);
        }
        if kind == Kind::Bool && value.kind != Kind::Bool {
            return self.is_nonzero(value);
        }
        self.cast(value, kind)
    }

    pub(super) fn load_place(&mut self, address: ValueId) -> Result<Vec<Id>> {
        let kind = self.function.values[address as usize].kind;
        let mut parts = Vec::new();
        for place in self.places(address)? {
            let stored = self.stored_kind(place.kind, is_shared(place.class));
            let value = self.load_pointer(place.pointer, stored, 1);
            let wanted = match self.module.kind(kind) {
                Type::Pointer { to, .. } => self.number_kind(*to),
                _ => stored,
            };
            parts.push(self.as_kind(value, wanted).id);
        }
        Ok(parts)
    }

    pub(super) fn store_place(&mut self, address: ValueId, value: ValueId) -> Result<()> {
        let kind = self.kind_of(value);
        for (place, id) in self.places(address)?.into_iter().zip(self.parts(value)?) {
            let stored = self.stored_kind(place.kind, is_shared(place.class));
            let value = Value { id, kind, count: 1 };
            let value = self.as_kind(value, stored);
            self.build.emit(op::STORE, &[place.pointer, value.id]);
        }
        Ok(())
    }

    pub(super) fn need_atomics(&mut self, kind: Kind) {
        if kind.bits() == 64 {
            self.needs(&[capability::INT64_ATOMICS]);
        }
    }

    pub(super) fn shared_atomic(
        &mut self,
        operator: u32,
        address: ValueId,
        value: ValueId,
    ) -> Result<Id> {
        let operation = match operator {
            0 => op::ATOMIC_EXCHANGE,
            1 => op::ATOMIC_I_ADD,
            2 => op::ATOMIC_I_SUB,
            3 => op::ATOMIC_AND,
            5 => op::ATOMIC_OR,
            6 => op::ATOMIC_XOR,
            7 => op::ATOMIC_S_MAX,
            8 => op::ATOMIC_S_MIN,
            9 => op::ATOMIC_U_MAX,
            10 => op::ATOMIC_U_MIN,
            operator => return Err(Error::Unsupported(format!("atomic {operator}"))),
        };
        let place = self.place(address)?;
        let stored = self.stored_kind(place.kind, true);
        self.need_atomics(stored);
        let value = self.typed(value)?;
        let wanted = value.kind;
        let value = self.as_kind(value, stored);
        let (scope, order) = (self.number(SCOPE_WORKGROUP), self.number(NO_ORDER));
        let before = self.compute(
            operation,
            stored,
            1,
            &[place.pointer, scope, order, value.id],
        );
        Ok(self.as_kind(before, wanted).id)
    }

    pub(super) fn shared_exchange(
        &mut self,
        address: ValueId,
        expected: ValueId,
        value: ValueId,
    ) -> Result<[Id; 2]> {
        let place = self.place(address)?;
        let stored = self.stored_kind(place.kind, true);
        self.need_atomics(stored);
        let expected = self.typed(expected)?;
        let wanted = expected.kind;
        let expected = self.as_kind(expected, stored);
        let value = self.typed(value)?;
        let value = self.as_kind(value, stored);
        let (scope, order) = (self.number(SCOPE_WORKGROUP), self.number(NO_ORDER));
        let operands = [place.pointer, scope, order, order, value.id, expected.id];
        let before = self.compute(op::ATOMIC_COMPARE_EXCHANGE, stored, 1, &operands);
        let is_same = self.compute(op::I_EQUAL, Kind::Bool, 1, &[before.id, expected.id]);
        Ok([self.as_kind(before, wanted).id, is_same.id])
    }
}
