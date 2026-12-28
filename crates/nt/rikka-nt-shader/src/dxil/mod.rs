mod bits;
mod code;
mod entry;
mod feedback;
mod flow;
mod library;
mod memory;
mod meshes;
mod module;
mod multiples;
mod operations;
mod rays;
mod resources;
mod stages;
mod waves;

use std::collections::{BTreeMap, BTreeSet};
use std::ops::{Deref, DerefMut};

use crate::emit::Emitter;
use crate::emit::values::{Kind, Value};
use crate::spirv::{Id, capability, decoration, op};
use crate::{Adaptation, Compiled, Error, Interface, PrimitiveInput, Processor, Result, Stage};
use code::{Argument, Frame, fixed_place, source};
use entry::{Contents, Entry};
pub use library::Library;
use module::{
    Constant, Definition, Function, Instruction, Module, Operation, Type, TypeId, ValueId,
};

#[derive(Clone, Copy, Debug)]
struct Header {
    stage: u32,
    start: usize,
    len: usize,
}

impl Header {
    fn read(code: &[u32]) -> Option<Self> {
        const MAGIC: u32 = u32::from_le_bytes(*b"DXIL");
        const MAGIC_AT: usize = 2;
        let [version, _, magic, _, offset, len, ..] = *code else {
            return None;
        };
        (magic == MAGIC).then_some(Self {
            stage: version >> 16,
            start: MAGIC_AT * size_of::<u32>() + offset as usize,
            len: len as usize,
        })
    }

    fn bitcode(&self, code: &[u32]) -> Result<Vec<u8>> {
        let bytes: Vec<u8> = code.iter().flat_map(|word| word.to_le_bytes()).collect();
        let bitcode = bytes.get(self.start..self.start + self.len);
        Ok(bitcode.ok_or(Error::Truncated)?.to_vec())
    }
}

pub(crate) fn is_dxil(code: &[u32]) -> bool {
    Header::read(code).is_some()
}

pub(crate) fn stage_of(code: &[u32]) -> Result<Stage> {
    entry::stage_from(Header::read(code).ok_or(Error::Truncated)?.stage)
}

fn read(code: &[u32]) -> Result<(Module, Entry)> {
    let header = Header::read(code).ok_or(Error::Truncated)?;
    let stage = entry::stage_from(header.stage)?;
    let module = Module::read(&header.bitcode(code)?)?;
    let entry = Entry::read(&module, stage)?;
    Ok((module, entry))
}

pub(crate) fn primitive_inputs(mesh: &[u32], pixel: &[u32]) -> Result<Vec<PrimitiveInput>> {
    let ((_, mesh), (_, pixel)) = (read(mesh)?, read(pixel)?);
    Ok(meshes::primitive_inputs(&mesh, &pixel))
}

pub(crate) fn compile(
    code: &[u32],
    adaptation: &Adaptation,
    processor: Processor,
) -> Result<Compiled> {
    let (module, entry) = read(code)?;
    let interface = entry.interface();
    let mut lowering = Lowering::new(&module, &entry, &interface, adaptation, processor);
    lowering.run()?;
    Ok(lowering.finish())
}

fn is_handle(function: &Function, value: ValueId) -> bool {
    function
        .values
        .get(value as usize)
        .is_some_and(|value| Some(value.kind) == function.handle)
}

struct Lowering<'a> {
    emit: Emitter<'a>,
    module: &'a Module,
    entry: &'a Entry,
    function: &'a Function,
    frame: Frame,
    is_open: bool,
    globals: BTreeMap<u32, Id>,
    atomics: BTreeSet<Contents>,
    active: Vec<u32>,
    stage_state: stages::State,
}

impl<'a> Deref for Lowering<'a> {
    type Target = Emitter<'a>;

    fn deref(&self) -> &Self::Target {
        &self.emit
    }
}

impl DerefMut for Lowering<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.emit
    }
}

impl<'a> Lowering<'a> {
    fn new(
        module: &'a Module,
        entry: &'a Entry,
        interface: &'a Interface,
        adaptation: &'a Adaptation,
        processor: Processor,
    ) -> Self {
        Self {
            emit: Emitter::new(entry.stage, interface, adaptation, processor),
            module,
            entry,
            function: &module.functions[entry.function.unwrap_or_default() as usize],
            frame: Frame::default(),
            is_open: true,
            globals: BTreeMap::new(),
            atomics: BTreeSet::new(),
            active: Vec::new(),
            stage_state: stages::State::default(),
        }
    }

    fn run(&mut self) -> Result<()> {
        self.keep_special_numbers();
        self.survey();
        self.declare_stage()?;
        self.main()
    }

    fn inline(&mut self, index: u32, arguments: Vec<Argument>, is_entry: bool) -> Result<Vec<Id>> {
        if self.active.contains(&index) {
            return Err(Error::Unsupported("recursion".to_owned()));
        }
        let module = self.module;
        let function = &module.functions[index as usize];
        if function.blocks.is_empty() {
            return Err(Error::Undeclared(function.name.clone()));
        }
        let code = flow::nest(function)?;
        let mut frame = Frame::new(module, function, &code, is_entry);
        frame.arguments = arguments;
        let outer = std::mem::replace(&mut self.frame, frame);
        let outer_function = std::mem::replace(&mut self.function, function);
        self.active.push(index);
        self.body(&code)?;
        self.active.pop();
        self.function = outer_function;
        let frame = std::mem::replace(&mut self.frame, outer);
        let Type::Function { returns, .. } = module.kind(function.kind) else {
            return Err(Error::Damaged("function"));
        };
        let parts = (0u32..).zip(frame.returned).map(|(part, variable)| {
            let kind = self.kind_within(*returns, part);
            self.load_pointer(variable, kind, 1).id
        });
        Ok(parts.collect())
    }

    fn finish(mut self) -> Compiled {
        if self.is_open {
            self.build.emit(op::RETURN, &[]);
        }
        Compiled {
            stage: self.emit.stage,
            constant_buffers: 0,
            samplers: 0,
            resources: BTreeMap::new(),
            unordered: BTreeMap::new(),
            changed: BTreeSet::new(),
            counters: 0,
            tessellation: self.emit.tessellation,
            shapes: BTreeMap::new(),
            wave_sizes: self.entry.wave_sizes,
            spirv: self.emit.build.finish(self.emit.stage.model()),
        }
    }

    fn number_kind(&self, kind: TypeId) -> Kind {
        let is_short = self.entry.flags.has_short_numbers();
        match self.module.kind(kind) {
            Type::Float(16) if is_short => Kind::Half,
            Type::Float(64) => Kind::Double,
            Type::Float(_) => Kind::Float,
            Type::Integer(1) => Kind::Bool,
            Type::Integer(16) if is_short => Kind::Short,
            Type::Integer(64) => Kind::Long,
            Type::Vector { of, .. } => self.number_kind(*of),
            _ => Kind::Unsigned,
        }
    }

    fn kind_within(&self, kind: TypeId, part: u32) -> Kind {
        match self.module.kind(kind) {
            Type::Struct { fields, .. } => fields
                .get(part as usize)
                .map_or(Kind::Unsigned, |field| self.number_kind(*field)),
            _ => self.number_kind(kind),
        }
    }

    fn part_count(&self, value: ValueId) -> u32 {
        let kind = self.function.values[value as usize].kind;
        self.module.part_count(kind)
    }

    fn kind_of(&self, value: ValueId) -> Kind {
        self.number_kind(self.function.values[value as usize].kind)
    }

    fn kind_of_part(&self, (value, part): (ValueId, u32)) -> Kind {
        self.kind_within(self.function.values[value as usize].kind, part)
    }

    fn constant_of(&self, value: ValueId) -> Option<&'a Constant> {
        let function = self.function;
        match &function.values.get(value as usize)?.definition {
            Definition::Constant(constant) => Some(constant),
            _ => None,
        }
    }

    fn constant_number(&self, value: ValueId) -> Option<u64> {
        match self.constant_of(value)? {
            Constant::Integer(number) | Constant::Float(number) => Some(*number),
            Constant::Null | Constant::Undefined => Some(0),
            _ => None,
        }
    }

    fn is_undefined(&self, value: ValueId) -> bool {
        matches!(self.constant_of(value), Some(Constant::Undefined))
    }

    fn fixed(&self, value: ValueId) -> Result<u32> {
        self.constant_number(value)
            .map(|number| number as u32)
            .ok_or_else(|| Error::Unsupported("argument that is not constant".to_owned()))
    }

    fn value(&mut self, value: ValueId) -> Result<Id> {
        self.part(source(self.function, value))
    }

    fn part(&mut self, (value, part): (ValueId, u32)) -> Result<Id> {
        let kind = self.kind_of_part((value, part));
        let function = self.function;
        let known = &function.values[value as usize];
        match &known.definition {
            Definition::Constant(Constant::Aggregate(parts)) => {
                let part = parts.get(part as usize).ok_or(Error::Damaged("constant"))?;
                self.value(*part)
            }
            Definition::Constant(Constant::Data(parts)) => {
                let bits = parts.get(part as usize).ok_or(Error::Damaged("constant"))?;
                let constant = if kind.is_real() {
                    Constant::Float(*bits)
                } else {
                    Constant::Integer(*bits)
                };
                let of = match self.module.kind(known.kind) {
                    Type::Vector { of, .. } | Type::Array { of, .. } => *of,
                    _ => known.kind,
                };
                Ok(self.scalar_constant(of, kind, &constant))
            }
            Definition::Constant(constant) => Ok(self.scalar_constant(known.kind, kind, constant)),
            Definition::Argument(index) => match self.frame.arguments.get(*index as usize) {
                Some(Argument::Parts(parts)) => parts
                    .get(part as usize)
                    .copied()
                    .ok_or(Error::Damaged("argument")),
                _ => Err(Error::Damaged("argument")),
            },
            Definition::Instruction { .. } => self.made((value, part)),
            Definition::Global(_) | Definition::Function(_) => {
                Err(Error::UnsupportedOperand("address".to_owned()))
            }
        }
    }

    fn parts(&mut self, value: ValueId) -> Result<Vec<Id>> {
        match self.part_count(value) {
            1 => Ok(vec![self.value(value)?]),
            count => (0..count).map(|part| self.part((value, part))).collect(),
        }
    }

    fn scalar_constant(&mut self, stored: TypeId, kind: Kind, constant: &Constant) -> Id {
        let bits = match constant {
            Constant::Integer(bits) => *bits,
            Constant::Float(bits)
                if kind == Kind::Float && *self.module.kind(stored) == Type::Float(16) =>
            {
                half_to_float(*bits as u32).to_bits().into()
            }
            Constant::Float(bits) => *bits,
            _ => 0,
        };
        self.wide_constant(kind, bits)
    }

    fn typed(&mut self, value: ValueId) -> Result<Value> {
        Ok(Value {
            id: self.value(value)?,
            kind: self.kind_of(value),
            count: 1,
        })
    }

    fn vector(&mut self, values: &[ValueId]) -> Result<Value> {
        let parts = values
            .iter()
            .map(|value| self.typed(*value))
            .collect::<Result<Vec<_>>>()?;
        Ok(self.join(&parts))
    }

    fn instruction(&mut self, instruction: &'a Instruction) -> Result<()> {
        let result = instruction.result;
        let made = match &instruction.operation {
            Operation::Binary {
                operator,
                operands,
                is_fast,
            } => self.binary(*operator, *operands, *is_fast)?,
            Operation::Cast { operator, operand } => {
                let Some(result) = result else {
                    return Ok(());
                };
                if matches!(
                    self.module.kind(self.function.values[result as usize].kind),
                    Type::Pointer { .. }
                ) {
                    return Ok(());
                }
                self.convert(*operator, *operand, result)?
            }
            Operation::Compare {
                predicate,
                operands,
            } => self.comparison(*predicate, *operands)?,
            Operation::Select {
                condition,
                operands,
            } => {
                let condition = self.value(*condition)?;
                let (first, second) = (self.parts(operands[0])?, self.parts(operands[1])?);
                let chosen: Vec<Id> = (0u32..)
                    .zip(first.into_iter().zip(second))
                    .map(|(part, (first, second))| {
                        let kind = self.kind_of_part((operands[0], part));
                        self.compute(op::SELECT, kind, 1, &[condition, first, second])
                            .id
                    })
                    .collect();
                if let Some(result) = result {
                    self.define(result, &chosen);
                }
                return Ok(());
            }
            Operation::Load(at) => {
                let Some(result) = result else {
                    return Ok(());
                };
                let kind = self.function.values[result as usize].kind;
                if !matches!(self.module.kind(kind), Type::Struct { .. }) {
                    let parts = self.load_place(*at)?;
                    self.define(result, &parts);
                }
                return Ok(());
            }
            Operation::ExtractElement { from, index } => {
                if fixed_place(self.function, *index).is_some() {
                    return Ok(());
                }
                let parts = self.parts(*from)?;
                let kind = self.kind_of(*from);
                let parts: Vec<Value> = parts
                    .into_iter()
                    .map(|id| Value { id, kind, count: 1 })
                    .collect();
                let whole = self.join(&parts);
                let index = self.value(*index)?;
                self.compute(op::VECTOR_EXTRACT_DYNAMIC, kind, 1, &[whole.id, index])
                    .id
            }
            Operation::Insert { into, value, index } => {
                let mut parts = self.parts(*into)?;
                let value = self.value(*value)?;
                *parts
                    .get_mut(*index as usize)
                    .ok_or(Error::Damaged("place"))? = value;
                if let Some(result) = result {
                    self.define(result, &parts);
                }
                return Ok(());
            }
            Operation::InsertElement { into, value, index } => {
                let parts = self.with_element(*into, *value, *index)?;
                if let Some(result) = result {
                    self.define(result, &parts);
                }
                return Ok(());
            }
            Operation::Shuffle { operands, places } => {
                let parts = self.shuffle(*operands, *places)?;
                if let Some(result) = result {
                    self.define(result, &parts);
                }
                return Ok(());
            }
            Operation::Store { to, value } => return self.store_place(*to, *value),
            Operation::Atomic {
                operator,
                at,
                value,
            } => self.shared_atomic(*operator, *at, *value)?,
            Operation::CompareExchange {
                at,
                expected,
                value,
            } => {
                let parts = self.shared_exchange(*at, *expected, *value)?;
                if let Some(result) = result {
                    self.define(result, &parts);
                }
                return Ok(());
            }
            Operation::Call {
                function,
                arguments,
            } => return self.call(*function, arguments, result),
            Operation::Allocate(kind) => {
                let kind = self.memory_kind(*kind, false);
                let variable = self.build.local(kind);
                if let Some(result) = result {
                    self.frame.allocated.insert(result, variable);
                }
                return Ok(());
            }
            Operation::Element { .. } | Operation::Extract { .. } => return Ok(()),
            Operation::Fence => return Ok(()),
            operation => return Err(Error::Unsupported(format!("{operation:?}"))),
        };
        if let Some(result) = result {
            self.define(result, &[made]);
        }
        Ok(())
    }

    fn with_element(&mut self, into: ValueId, value: ValueId, index: ValueId) -> Result<Vec<Id>> {
        let mut parts = self.parts(into)?;
        let (value, kind) = (self.value(value)?, self.kind_of(value));
        if let Some(place) = fixed_place(self.function, index) {
            *parts
                .get_mut(place as usize)
                .ok_or(Error::Damaged("place"))? = value;
            return Ok(parts);
        }
        let index = self.value(index)?;
        for (place, part) in (0u32..).zip(&mut parts) {
            let place = self.number(place);
            let is_wanted = self.compute(op::I_EQUAL, Kind::Bool, 1, &[index, place]);
            *part = self
                .compute(op::SELECT, kind, 1, &[is_wanted.id, value, *part])
                .id;
        }
        Ok(parts)
    }

    fn shuffle(&mut self, operands: [ValueId; 2], places: ValueId) -> Result<Vec<Id>> {
        let mut all = self.parts(operands[0])?;
        all.extend(self.parts(operands[1])?);
        let places: Vec<usize> = match self.constant_of(places) {
            Some(Constant::Data(places)) => places.iter().map(|place| *place as usize).collect(),
            Some(Constant::Aggregate(places)) => places
                .iter()
                .map(|place| self.constant_number(*place).unwrap_or_default() as usize)
                .collect(),
            Some(_) => vec![0; self.part_count(places) as usize],
            None => return Err(Error::Damaged("shuffle")),
        };
        places
            .into_iter()
            .map(|place| all.get(place).copied().ok_or(Error::Damaged("shuffle")))
            .collect()
    }

    fn call(
        &mut self,
        function: ValueId,
        arguments: &'a [ValueId],
        result: Option<ValueId>,
    ) -> Result<()> {
        let Definition::Function(index) = self.function.values[function as usize].definition else {
            return Err(Error::Damaged("call"));
        };
        let called = &self.module.functions[index as usize];
        if called.name.starts_with("dx.op.") {
            let number = self.fixed(*arguments.first().ok_or(Error::Damaged("call"))?)?;
            return self.operation(number, arguments, result);
        }
        if called.is_declaration {
            if called.name.starts_with("llvm.") {
                return Ok(());
            }
            return Err(Error::Undeclared(called.name.clone()));
        }
        let arguments = arguments
            .iter()
            .map(|argument| {
                let kind = self.function.values[*argument as usize].kind;
                Ok(if matches!(self.module.kind(kind), Type::Pointer { .. }) {
                    Argument::Place(self.way(*argument)?)
                } else {
                    Argument::Parts(self.parts(*argument)?)
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let returned = self.inline(index, arguments, false)?;
        if let Some(result) = result {
            self.define(result, &returned);
        }
        Ok(())
    }

    fn binary(&mut self, operator: u32, operands: [ValueId; 2], is_fast: bool) -> Result<Id> {
        let first = self.typed(operands[0])?;
        let second = self.value(operands[1])?;
        let kind = first.kind;
        let operation = if kind.is_real() {
            match operator {
                0 => op::F_ADD,
                1 => op::F_SUB,
                2 => op::F_MUL,
                3 | 4 => op::F_DIV,
                _ => op::F_REM,
            }
        } else if kind == Kind::Bool {
            match operator {
                2 | 10 => op::LOGICAL_AND,
                11 => op::LOGICAL_OR,
                _ => op::LOGICAL_NOT_EQUAL,
            }
        } else {
            match operator {
                0 => op::I_ADD,
                1 => op::I_SUB,
                2 => op::I_MUL,
                3 => op::U_DIV,
                4 => op::S_DIV,
                5 => op::U_MOD,
                6 => op::S_REM,
                7 => op::SHIFT_LEFT_LOGICAL,
                8 => op::SHIFT_RIGHT_LOGICAL,
                9 => op::SHIFT_RIGHT_ARITHMETIC,
                10 => op::BITWISE_AND,
                11 => op::BITWISE_OR,
                _ => op::BITWISE_XOR,
            }
        };
        let id = self.compute(operation, kind, 1, &[first.id, second]).id;
        if kind.is_real() && !is_fast {
            self.build.decorate(id, decoration::NO_CONTRACTION, &[]);
        }
        Ok(id)
    }

    fn convert(&mut self, operator: u32, operand: ValueId, result: ValueId) -> Result<Id> {
        let from = self.typed(operand)?;
        let to = self.kind_of(result);
        let is_same = from.kind.bits() == to.bits();
        let operation = match operator {
            0 | 1 if to == Kind::Bool => {
                let one = self.wide_constant(from.kind, 1);
                let bit = self.compute(op::BITWISE_AND, from.kind, 1, &[from.id, one]);
                let zero = self.wide_constant(from.kind, 0);
                return Ok(self
                    .compute(op::I_NOT_EQUAL, Kind::Bool, 1, &[bit.id, zero])
                    .id);
            }
            0..=2 | 5 | 6 if from.kind == Kind::Bool => {
                let set = match operator {
                    2 => u64::MAX,
                    5 | 6 => {
                        let one = if operator == 6 { -1.0f32 } else { 1.0 };
                        real_bits(to, one)
                    }
                    _ => 1,
                };
                let set = self.wide_constant(to, set);
                let clear = self.wide_constant(to, 0);
                return Ok(self.compute(op::SELECT, to, 1, &[from.id, set, clear]).id);
            }
            0..=2 | 7 | 8 if is_same => return Ok(from.id),
            0 | 1 => op::U_CONVERT,
            2 => op::S_CONVERT,
            3 => op::CONVERT_F_TO_U,
            4 => op::CONVERT_F_TO_S,
            5 => op::CONVERT_U_TO_F,
            6 => op::CONVERT_S_TO_F,
            7 | 8 => op::F_CONVERT,
            11 => return Ok(self.cast(from, to).id),
            operator => return Err(Error::Unsupported(format!("cast {operator}"))),
        };
        Ok(self.compute(operation, to, 1, &[from.id]).id)
    }

    fn comparison(&mut self, predicate: u32, operands: [ValueId; 2]) -> Result<Id> {
        let first = self.typed(operands[0])?;
        let second = self.value(operands[1])?;
        let operation = match (predicate, first.kind) {
            (0, _) => return Ok(self.wide_constant(Kind::Bool, 0)),
            (15, _) => return Ok(self.wide_constant(Kind::Bool, 1)),
            (1, _) => op::F_ORD_EQUAL,
            (2, _) => op::F_ORD_GREATER_THAN,
            (3, _) => op::F_ORD_GREATER_EQUAL,
            (4, _) => op::F_ORD_LESS_THAN,
            (5, _) => op::F_ORD_LESS_EQUAL,
            (6, _) => op::F_ORD_NOT_EQUAL,
            (7 | 8, _) => {
                let nan =
                    [first.id, second].map(|id| self.compute(op::IS_NAN, Kind::Bool, 1, &[id]).id);
                let any = self.compute(op::LOGICAL_OR, Kind::Bool, 1, &nan).id;
                return Ok(if predicate == 8 {
                    any
                } else {
                    self.compute(op::LOGICAL_NOT, Kind::Bool, 1, &[any]).id
                });
            }
            (9, _) => op::F_UNORD_EQUAL,
            (10, _) => op::F_UNORD_GREATER_THAN,
            (11, _) => op::F_UNORD_GREATER_EQUAL,
            (12, _) => op::F_UNORD_LESS_THAN,
            (13, _) => op::F_UNORD_LESS_EQUAL,
            (14, _) => op::F_UNORD_NOT_EQUAL,
            (32, Kind::Bool) => op::LOGICAL_EQUAL,
            (33, Kind::Bool) => op::LOGICAL_NOT_EQUAL,
            (32, _) => op::I_EQUAL,
            (33, _) => op::I_NOT_EQUAL,
            (34, _) => op::U_GREATER_THAN,
            (35, _) => op::U_GREATER_EQUAL,
            (36, _) => op::U_LESS_THAN,
            (37, _) => op::U_LESS_EQUAL,
            (38, _) => op::S_GREATER_THAN,
            (39, _) => op::S_GREATER_EQUAL,
            (40, _) => op::S_LESS_THAN,
            (41, _) => op::S_LESS_EQUAL,
            (predicate, _) => {
                return Err(Error::Unsupported(format!("comparison {predicate}")));
            }
        };
        Ok(self
            .compute(operation, Kind::Bool, 1, &[first.id, second])
            .id)
    }

    fn needs(&mut self, capabilities: &[u32]) {
        for capability in capabilities {
            self.build.capability(*capability);
        }
    }

    fn needs_demotion(&mut self) {
        self.needs(&[capability::DEMOTE]);
    }
}

fn real_bits(kind: Kind, value: f32) -> u64 {
    match kind {
        Kind::Double => f64::from(value).to_bits(),
        Kind::Half => u64::from(float_to_half(value)),
        _ => value.to_bits().into(),
    }
}

fn half_to_float(bits: u32) -> f32 {
    const MANTISSA_BITS: u32 = 10;
    const MOST: u32 = 0x1f;
    let sign = if bits & 0x8000 == 0 { 1.0 } else { -1.0 };
    let exponent = bits >> MANTISSA_BITS & MOST;
    let part = (bits & 0x3ff) as f32 / 1024.0;
    sign * match exponent {
        0 => part * 2f32.powi(-14),
        MOST if part == 0.0 => f32::INFINITY,
        MOST => f32::NAN,
        exponent => (1.0 + part) * 2f32.powi(exponent as i32 - 15),
    }
}

fn float_to_half(value: f32) -> u16 {
    let sign = if value.is_sign_negative() { 0x8000 } else { 0 };
    let size = value.abs();
    if size == 0.0 {
        return sign;
    }
    let exponent = size.log2().floor() as i32;
    let part = ((size / 2f32.powi(exponent) - 1.0) * 1024.0).round() as u16;
    sign | ((((exponent + 15) as u16) << 10) + part)
}
