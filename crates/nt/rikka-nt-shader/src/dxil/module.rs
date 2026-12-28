use std::collections::{BTreeMap, HashMap};

use super::bits::{self, Block, Entry, Record};
use crate::{Error, Result};

pub(super) type TypeId = u32;
pub(super) type ValueId = u32;
pub(super) type BlockId = u32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Type {
    Void,
    Float(u32),
    Integer(u32),
    Pointer { to: TypeId, space: u32 },
    Array { len: u32, of: TypeId },
    Vector { len: u32, of: TypeId },
    Struct { name: String, fields: Vec<TypeId> },
    Function { returns: TypeId, takes: Vec<TypeId> },
    Other,
}

#[derive(Clone, Debug)]
pub(super) enum Constant {
    Null,
    Undefined,
    Integer(u64),
    Float(u64),
    Aggregate(Vec<ValueId>),
    Data(Vec<u64>),
    Element {
        base: ValueId,
        indices: Vec<ValueId>,
    },
    Cast(ValueId),
}

#[derive(Clone, Debug)]
pub(super) enum Definition {
    Global(u32),
    Function(u32),
    Constant(Constant),
    Argument(u32),
    Instruction { block: BlockId, index: u32 },
}

#[derive(Clone, Debug)]
pub(super) struct Value {
    pub(super) kind: TypeId,
    pub(super) definition: Definition,
}

#[derive(Clone, Debug)]
pub(super) struct Global {
    pub(super) holds: TypeId,
    pub(super) space: u32,
    pub(super) initial: Option<ValueId>,
}

#[derive(Clone, Debug)]
pub(super) enum Operation {
    Binary {
        operator: u32,
        operands: [ValueId; 2],
        is_fast: bool,
    },
    Cast {
        operator: u32,
        operand: ValueId,
    },
    Compare {
        predicate: u32,
        operands: [ValueId; 2],
    },
    Select {
        condition: ValueId,
        operands: [ValueId; 2],
    },
    Phi(Vec<(ValueId, BlockId)>),
    Allocate(TypeId),
    Load(ValueId),
    Store {
        to: ValueId,
        value: ValueId,
    },
    Element {
        base: ValueId,
        indices: Vec<ValueId>,
    },
    Extract {
        from: ValueId,
        index: u32,
    },
    ExtractElement {
        from: ValueId,
        index: ValueId,
    },
    Insert {
        into: ValueId,
        value: ValueId,
        index: u32,
    },
    InsertElement {
        into: ValueId,
        value: ValueId,
        index: ValueId,
    },
    Shuffle {
        operands: [ValueId; 2],
        places: ValueId,
    },
    Call {
        function: ValueId,
        arguments: Vec<ValueId>,
    },
    Atomic {
        operator: u32,
        at: ValueId,
        value: ValueId,
    },
    CompareExchange {
        at: ValueId,
        expected: ValueId,
        value: ValueId,
    },
    Fence,
    Return(Option<ValueId>),
    Branch(BlockId),
    Fork {
        condition: ValueId,
        targets: [BlockId; 2],
    },
    Switch {
        on: ValueId,
        default: BlockId,
        cases: Vec<(ValueId, BlockId)>,
    },
    Unreachable,
}

#[derive(Clone, Debug)]
pub(super) struct Instruction {
    pub(super) result: Option<ValueId>,
    pub(super) operation: Operation,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Function {
    pub(super) name: String,
    pub(super) kind: TypeId,
    pub(super) is_declaration: bool,
    pub(super) values: Vec<Value>,
    pub(super) blocks: Vec<Vec<Instruction>>,
    pub(super) handle: Option<TypeId>,
}

#[derive(Clone, Debug)]
pub(super) enum Metadata {
    Text(String),
    Value(ValueId),
    Node(Vec<Option<u32>>),
    Other,
}

#[derive(Debug, Default)]
pub(super) struct Module {
    pub(super) types: Vec<Type>,
    pub(super) globals: Vec<Global>,
    pub(super) functions: Vec<Function>,
    pub(super) values: Vec<Value>,
    pub(super) metadata: Vec<Metadata>,
    pub(super) named: HashMap<String, Vec<u32>>,
}

mod block {
    pub(super) const MODULE: u32 = 8;
    pub(super) const CONSTANTS: u32 = 11;
    pub(super) const FUNCTION: u32 = 12;
    pub(super) const NAMES: u32 = 14;
    pub(super) const METADATA: u32 = 15;
    pub(super) const TYPES: u32 = 17;
}

fn text(values: &[u64]) -> String {
    values
        .iter()
        .map(|letter| char::from(*letter as u8))
        .collect()
}

fn signed(value: u64) -> i64 {
    if value & 1 == 0 {
        (value >> 1) as i64
    } else if value == 1 {
        i64::MIN
    } else {
        -((value >> 1) as i64)
    }
}

fn damaged() -> Error {
    Error::Damaged("record")
}

fn at(record: &Record, index: usize) -> Result<u64> {
    record.values.get(index).copied().ok_or_else(damaged)
}

impl Module {
    pub(super) fn read(bitcode: &[u8]) -> Result<Self> {
        let blocks = bits::read(bitcode)?;
        let root = blocks
            .iter()
            .find(|found| found.id == block::MODULE)
            .ok_or(Error::Damaged("module"))?;
        let mut module = Self::default();
        let mut bodies = Vec::new();
        for types in root.blocks(block::TYPES) {
            module.read_types(types)?;
        }
        let mut has_bodies = Vec::new();
        for entry in &root.entries {
            match entry {
                Entry::Record(record) => module.read_global(record, &mut has_bodies)?,
                Entry::Block(found) => match found.id {
                    block::CONSTANTS => module.values_from(found)?,
                    block::METADATA => module.read_metadata(found)?,
                    block::NAMES => module.read_names(found)?,
                    block::FUNCTION => bodies.push(found),
                    _ => {}
                },
            }
        }
        for (function, body) in has_bodies.into_iter().zip(bodies) {
            module.read_function(function, body)?;
        }
        Ok(module)
    }

    pub(super) fn kind(&self, id: TypeId) -> &Type {
        self.types.get(id as usize).unwrap_or(&Type::Other)
    }

    fn read_types(&mut self, types: &Block) -> Result<()> {
        let mut name = String::new();
        for record in types.records() {
            let ids = |from: usize| -> Vec<TypeId> {
                record.values[from.min(record.values.len())..]
                    .iter()
                    .map(|id| *id as TypeId)
                    .collect()
            };
            let kind = match record.code {
                1 => continue,
                2 => Type::Void,
                3 => Type::Float(32),
                4 => Type::Float(64),
                7 => Type::Integer(at(record, 0)? as u32),
                8 => Type::Pointer {
                    to: at(record, 0)? as TypeId,
                    space: at(record, 1).unwrap_or_default() as u32,
                },
                10 => Type::Float(16),
                11 => Type::Array {
                    len: at(record, 0)? as u32,
                    of: at(record, 1)? as TypeId,
                },
                12 => Type::Vector {
                    len: at(record, 0)? as u32,
                    of: at(record, 1)? as TypeId,
                },
                18 => Type::Struct {
                    name: String::new(),
                    fields: ids(1),
                },
                19 => {
                    name = text(&record.values);
                    continue;
                }
                6 | 20 => Type::Struct {
                    name: std::mem::take(&mut name),
                    fields: if record.code == 20 {
                        ids(1)
                    } else {
                        Vec::new()
                    },
                },
                21 => Type::Function {
                    returns: at(record, 1)? as TypeId,
                    takes: ids(2),
                },
                _ => Type::Other,
            };
            self.types.push(kind);
        }
        Ok(())
    }

    fn pointee(&self, kind: TypeId) -> TypeId {
        match self.kind(kind) {
            Type::Pointer { to, .. } => *to,
            _ => kind,
        }
    }

    pub(super) fn part_count(&self, kind: TypeId) -> u32 {
        match self.kind(kind) {
            Type::Vector { len, .. } => *len,
            Type::Struct { fields, .. } => fields.len() as u32,
            _ => 1,
        }
    }

    fn pointer_to(&mut self, to: TypeId, space: u32) -> TypeId {
        self.kind_like(Type::Pointer { to, space })
    }

    fn kind_like(&mut self, wanted: Type) -> TypeId {
        if let Some(known) = self.types.iter().position(|kind| *kind == wanted) {
            return known as TypeId;
        }
        self.types.push(wanted);
        self.types.len() as TypeId - 1
    }

    fn read_global(&mut self, record: &Record, has_bodies: &mut Vec<u32>) -> Result<()> {
        const GLOBAL: u32 = 7;
        const FUNCTION: u32 = 8;
        match record.code {
            GLOBAL => {
                const HAS_OWN_TYPE: u64 = 2;
                let kind = at(record, 0)? as TypeId;
                let flags = at(record, 1)?;
                let (holds, space, kind) = if flags & HAS_OWN_TYPE != 0 {
                    let space = (flags >> 2) as u32;
                    (kind, space, self.pointer_to(kind, space))
                } else {
                    let space = match self.kind(kind) {
                        Type::Pointer { space, .. } => *space,
                        _ => 0,
                    };
                    (self.pointee(kind), space, kind)
                };
                let initial = at(record, 2)?;
                self.values.push(Value {
                    kind,
                    definition: Definition::Global(self.globals.len() as u32),
                });
                self.globals.push(Global {
                    holds,
                    space,
                    initial: initial.checked_sub(1).map(|id| id as ValueId),
                });
            }
            FUNCTION => {
                let kind = self.pointee(at(record, 0)? as TypeId);
                let is_declaration = at(record, 2)? != 0;
                let index = self.functions.len() as u32;
                if !is_declaration {
                    has_bodies.push(index);
                }
                self.values.push(Value {
                    kind,
                    definition: Definition::Function(index),
                });
                self.functions.push(Function {
                    kind,
                    is_declaration,
                    ..Function::default()
                });
            }
            _ => {}
        }
        Ok(())
    }

    fn values_from(&mut self, constants: &Block) -> Result<()> {
        let mut values = std::mem::take(&mut self.values);
        let read = self.read_constants(constants, &mut values);
        self.values = values;
        read
    }

    fn read_constants(&self, constants: &Block, values: &mut Vec<Value>) -> Result<()> {
        let mut kind = 0;
        for record in constants.records() {
            let ids = |values: &[u64]| values.iter().map(|id| *id as ValueId).collect();
            let constant = match record.code {
                1 => {
                    kind = at(record, 0)? as TypeId;
                    continue;
                }
                2 => Constant::Null,
                4 => Constant::Integer(signed(at(record, 0)?) as u64),
                6 => Constant::Float(at(record, 0)?),
                7 => Constant::Aggregate(ids(&record.values)),
                8 => Constant::Data(record.values.clone()),
                9 => {
                    let mut letters = record.values.clone();
                    letters.push(0);
                    Constant::Data(letters)
                }
                11 => Constant::Cast(at(record, 2)? as ValueId),
                12 | 20 => {
                    let operands = &record.values[record.values.len() % 2..];
                    let mut places = operands
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|pair| pair[1] as ValueId);
                    Constant::Element {
                        base: places.next().ok_or_else(damaged)?,
                        indices: places.collect(),
                    }
                }
                22 => Constant::Data(record.values.clone()),
                _ => Constant::Undefined,
            };
            values.push(Value {
                kind,
                definition: Definition::Constant(constant),
            });
        }
        Ok(())
    }

    fn read_names(&mut self, names: &Block) -> Result<()> {
        const ENTRY: u32 = 1;
        for record in names.records().filter(|record| record.code == ENTRY) {
            let value = at(record, 0)? as usize;
            if let Some(Value {
                definition: Definition::Function(index),
                ..
            }) = self.values.get(value)
            {
                self.functions[*index as usize].name = text(&record.values[1..]);
            }
        }
        Ok(())
    }

    fn read_metadata(&mut self, metadata: &Block) -> Result<()> {
        let mut name = String::new();
        for record in metadata.records() {
            let entry = match record.code {
                1 => Metadata::Text(text(&record.values)),
                2 => Metadata::Value(at(record, 1)? as ValueId),
                3 | 5 => Metadata::Node(
                    record
                        .values
                        .iter()
                        .map(|id| id.checked_sub(1).map(|id| id as u32))
                        .collect(),
                ),
                4 => {
                    name = text(&record.values);
                    continue;
                }
                6 => continue,
                10 => {
                    let nodes = record.values.iter().map(|id| *id as u32).collect();
                    self.named.insert(std::mem::take(&mut name), nodes);
                    continue;
                }
                _ => Metadata::Other,
            };
            self.metadata.push(entry);
        }
        Ok(())
    }

    fn read_function(&mut self, index: u32, body: &Block) -> Result<()> {
        let kind = self.functions[index as usize].kind;
        let Type::Function { takes, .. } = self.kind(kind).clone() else {
            return Err(Error::Damaged("function"));
        };
        let mut values = self.values.clone();
        for (number, kind) in takes.into_iter().enumerate() {
            values.push(Value {
                kind,
                definition: Definition::Argument(number as u32),
            });
        }
        let mut reader = BodyReader {
            module: self,
            values,
            blocks: vec![Vec::new()],
            forward: BTreeMap::new(),
        };
        for entry in &body.entries {
            match entry {
                Entry::Block(found) if found.id == block::CONSTANTS => {
                    let mut values = std::mem::take(&mut reader.values);
                    reader.module.read_constants(found, &mut values)?;
                    reader.values = values;
                }
                Entry::Record(record) => reader.instruction(record)?,
                Entry::Block(_) => {}
            }
        }
        let BodyReader {
            values, mut blocks, ..
        } = reader;
        if blocks.last().is_some_and(Vec::is_empty) {
            blocks.pop();
        }
        let handle = self
            .types
            .iter()
            .position(|kind| matches!(kind, Type::Struct { name, .. } if name == "dx.types.Handle"))
            .map(|id| id as TypeId);
        let function = &mut self.functions[index as usize];
        function.values = values;
        function.handle = handle;
        function.blocks = blocks;
        Ok(())
    }
}

struct BodyReader<'a> {
    module: &'a mut Module,
    values: Vec<Value>,
    blocks: Vec<Vec<Instruction>>,
    forward: BTreeMap<ValueId, TypeId>,
}

struct Operands<'a> {
    values: &'a [u64],
    at: usize,
}

impl Operands<'_> {
    fn next(&mut self) -> Result<u64> {
        self.at += 1;
        self.values.get(self.at - 1).copied().ok_or_else(damaged)
    }

    fn left(&self) -> usize {
        self.values.len().saturating_sub(self.at)
    }
}

impl BodyReader<'_> {
    fn relative(&self, by: u64) -> ValueId {
        (self.values.len() as u32).wrapping_sub(by as u32)
    }

    fn typed(&mut self, operands: &mut Operands) -> Result<ValueId> {
        let id = self.relative(operands.next()?);
        if id as usize >= self.values.len() {
            let kind = operands.next()? as TypeId;
            self.forward.insert(id, kind);
        }
        Ok(id)
    }

    fn untyped(&self, operands: &mut Operands) -> Result<ValueId> {
        Ok(self.relative(operands.next()?))
    }

    fn kind_of(&self, id: ValueId) -> TypeId {
        self.values
            .get(id as usize)
            .map(|value| value.kind)
            .or_else(|| self.forward.get(&id).copied())
            .unwrap_or_default()
    }

    fn member(&self, kind: TypeId, index: Option<ValueId>) -> TypeId {
        match self.module.kind(kind) {
            Type::Array { of, .. } | Type::Vector { of, .. } => *of,
            Type::Struct { fields, .. } => {
                let index = index.and_then(|id| self.number(id)).unwrap_or_default();
                fields.get(index as usize).copied().unwrap_or(kind)
            }
            Type::Pointer { to, .. } => *to,
            _ => kind,
        }
    }

    fn number(&self, id: ValueId) -> Option<u64> {
        match &self.values.get(id as usize)?.definition {
            Definition::Constant(Constant::Integer(value)) => Some(*value),
            Definition::Constant(Constant::Null) => Some(0),
            _ => None,
        }
    }

    fn boolean(&mut self) -> TypeId {
        self.module.kind_like(Type::Integer(1))
    }

    fn push(&mut self, operation: Operation, kind: Option<TypeId>) {
        let block = self.blocks.len() as u32 - 1;
        let current = &mut self.blocks[block as usize];
        let result = kind.map(|kind| {
            self.values.push(Value {
                kind,
                definition: Definition::Instruction {
                    block,
                    index: current.len() as u32,
                },
            });
            self.values.len() as ValueId - 1
        });
        let ends_block = matches!(
            operation,
            Operation::Return(_)
                | Operation::Branch(_)
                | Operation::Fork { .. }
                | Operation::Switch { .. }
                | Operation::Unreachable
        );
        current.push(Instruction { result, operation });
        if ends_block {
            self.blocks.push(Vec::new());
        }
    }

    #[allow(clippy::too_many_lines)]
    fn instruction(&mut self, record: &Record) -> Result<()> {
        let mut operands = Operands {
            values: &record.values,
            at: 0,
        };
        let from = &mut operands;
        let (operation, kind) = match record.code {
            2 => {
                const UNSAFE: u64 = 1;
                let first = self.typed(from)?;
                let second = self.untyped(from)?;
                let operator = from.next()? as u32;
                let flags = from.next().unwrap_or_default();
                let operation = Operation::Binary {
                    operator,
                    operands: [first, second],
                    is_fast: flags & UNSAFE != 0,
                };
                (operation, Some(self.kind_of(first)))
            }
            3 => {
                let operand = self.typed(from)?;
                let kind = from.next()? as TypeId;
                let operator = from.next()? as u32;
                (Operation::Cast { operator, operand }, Some(kind))
            }
            5 | 29 => {
                let first = self.typed(from)?;
                let second = self.untyped(from)?;
                let condition = if record.code == 29 {
                    self.typed(from)?
                } else {
                    self.untyped(from)?
                };
                let operation = Operation::Select {
                    condition,
                    operands: [first, second],
                };
                (operation, Some(self.kind_of(first)))
            }
            6 => {
                let vector = self.typed(from)?;
                let index = self.typed(from)?;
                let kind = self.member(self.kind_of(vector), None);
                let operation = Operation::ExtractElement {
                    from: vector,
                    index,
                };
                (operation, Some(kind))
            }
            7 => {
                let into = self.typed(from)?;
                let value = self.untyped(from)?;
                let index = self.typed(from)?;
                let kind = self.kind_of(into);
                (Operation::InsertElement { into, value, index }, Some(kind))
            }
            8 => {
                let first = self.typed(from)?;
                let second = self.untyped(from)?;
                let places = self.typed(from)?;
                let of = self.member(self.kind_of(first), None);
                let len = self.module.part_count(self.kind_of(places));
                let kind = self.module.kind_like(Type::Vector { len, of });
                let operation = Operation::Shuffle {
                    operands: [first, second],
                    places,
                };
                (operation, Some(kind))
            }
            9 | 28 => {
                let first = self.typed(from)?;
                let second = self.untyped(from)?;
                let predicate = from.next()? as u32;
                let kind = self.boolean();
                let operation = Operation::Compare {
                    predicate,
                    operands: [first, second],
                };
                (operation, Some(kind))
            }
            10 => {
                let value = if from.left() > 0 {
                    Some(self.typed(from)?)
                } else {
                    None
                };
                (Operation::Return(value), None)
            }
            11 => {
                let target = from.next()? as BlockId;
                if from.left() == 0 {
                    (Operation::Branch(target), None)
                } else {
                    let other = from.next()? as BlockId;
                    let condition = self.untyped(from)?;
                    let operation = Operation::Fork {
                        condition,
                        targets: [target, other],
                    };
                    (operation, None)
                }
            }
            12 => {
                let _kind = from.next()?;
                let on = self.untyped(from)?;
                let default = from.next()? as BlockId;
                let mut cases = Vec::new();
                while from.left() >= 2 {
                    cases.push((from.next()? as ValueId, from.next()? as BlockId));
                }
                (Operation::Switch { on, default, cases }, None)
            }
            15 => (Operation::Unreachable, None),
            16 => {
                let kind = from.next()? as TypeId;
                let mut incoming = Vec::new();
                while from.left() >= 2 {
                    let by = signed(from.next()?);
                    let value = (self.values.len() as i64 - by) as ValueId;
                    incoming.push((value, from.next()? as BlockId));
                }
                (Operation::Phi(incoming), Some(kind))
            }
            19 => {
                const HAS_OWN_TYPE: u64 = 1 << 6;
                let kind = from.next()? as TypeId;
                let _count_kind = from.next()?;
                let _count = from.next()?;
                let flags = from.next()?;
                let (holds, kind) = if flags & HAS_OWN_TYPE != 0 {
                    (kind, self.module.pointer_to(kind, 0))
                } else {
                    (self.module.pointee(kind), kind)
                };
                (Operation::Allocate(holds), Some(kind))
            }
            20 | 41 => {
                let at = self.typed(from)?;
                let kind = if from.left() == 3 || record.code == 41 && from.left() == 5 {
                    from.next()? as TypeId
                } else {
                    self.module.pointee(self.kind_of(at))
                };
                (Operation::Load(at), Some(kind))
            }
            24 => {
                let to = self.typed(from)?;
                let value = self.untyped(from)?;
                (Operation::Store { to, value }, None)
            }
            44 | 45 => {
                let to = self.typed(from)?;
                let value = self.typed(from)?;
                (Operation::Store { to, value }, None)
            }
            26 => {
                let aggregate = self.typed(from)?;
                let index = from.next()? as u32;
                let kind = match self.module.kind(self.kind_of(aggregate)) {
                    Type::Struct { fields, .. } => fields.get(index as usize).copied(),
                    Type::Array { of, .. } => Some(*of),
                    _ => None,
                };
                let operation = Operation::Extract {
                    from: aggregate,
                    index,
                };
                (operation, Some(kind.ok_or_else(damaged)?))
            }
            27 => {
                let into = self.typed(from)?;
                let value = self.typed(from)?;
                let index = from.next()? as u32;
                let kind = self.kind_of(into);
                (Operation::Insert { into, value, index }, Some(kind))
            }
            4 | 30 | 43 => {
                if record.code == 43 {
                    let _is_inbounds = from.next()?;
                    let _kind = from.next()?;
                }
                let base = self.typed(from)?;
                let mut indices = Vec::new();
                while from.left() > 0 {
                    indices.push(self.typed(from)?);
                }
                let pointer = self.kind_of(base);
                let space = match self.module.kind(pointer) {
                    Type::Pointer { space, .. } => *space,
                    _ => 0,
                };
                let kind = indices
                    .iter()
                    .skip(1)
                    .fold(self.module.pointee(pointer), |kind, index| {
                        self.member(kind, Some(*index))
                    });
                let kind = self.module.pointer_to(kind, space);
                (Operation::Element { base, indices }, Some(kind))
            }
            34 => {
                const HAS_OWN_TYPE: u64 = 1 << 15;
                const HAS_MATH_FLAGS: u64 = 1 << 17;
                let _attributes = from.next()?;
                let convention = from.next()?;
                if convention & HAS_MATH_FLAGS != 0 {
                    from.next()?;
                }
                if convention & HAS_OWN_TYPE != 0 {
                    from.next()?;
                }
                let function = self.typed(from)?;
                let kind = self.module.pointee(self.kind_of(function));
                let Type::Function { returns, takes } = self.module.kind(kind).clone() else {
                    return Err(Error::Damaged("call"));
                };
                let mut arguments = Vec::with_capacity(takes.len());
                for _ in 0..takes.len() {
                    arguments.push(self.untyped(from)?);
                }
                let returns = (*self.module.kind(returns) != Type::Void).then_some(returns);
                let operation = Operation::Call {
                    function,
                    arguments,
                };
                (operation, returns)
            }
            38 => {
                let at = self.typed(from)?;
                let value = self.untyped(from)?;
                let operator = from.next()? as u32;
                let operation = Operation::Atomic {
                    operator,
                    at,
                    value,
                };
                (operation, Some(self.kind_of(value)))
            }
            37 | 46 => {
                let at = self.typed(from)?;
                let expected = if record.code == 46 {
                    self.typed(from)?
                } else {
                    self.untyped(from)?
                };
                let value = self.untyped(from)?;
                let boolean = self.boolean();
                let pair = Type::Struct {
                    name: String::new(),
                    fields: vec![self.kind_of(expected), boolean],
                };
                self.module.types.push(pair);
                let kind = self.module.types.len() as TypeId - 1;
                let operation = Operation::CompareExchange {
                    at,
                    expected,
                    value,
                };
                (operation, Some(kind))
            }
            36 => (Operation::Fence, None),
            1 | 33 | 35 | 55 => return Ok(()),
            code => return Err(Error::Unsupported(format!("instruction {code}"))),
        };
        self.push(operation, kind);
        Ok(())
    }
}
