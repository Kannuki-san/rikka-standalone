use super::Translator;
use super::control::Phase;
use super::decode::{Index, Operand, Register};
use crate::emit::roots::RegisterIndex;
use crate::emit::values::{Kind, Value};
use crate::spirv::{Id, built_in, math, op, storage};
use crate::{Error, Result};

impl Translator<'_> {
    pub(super) fn index(&mut self, index: &Index) -> Result<Id> {
        let base = self.number(index.base);
        let Some(relative) = &index.relative else {
            return Ok(base);
        };
        let by = self.load(relative, &[0], Kind::Unsigned)?;
        if index.base == 0 {
            return Ok(by.id);
        }
        Ok(self
            .compute(op::I_ADD, Kind::Unsigned, 1, &[by.id, base])
            .id)
    }

    fn pointer(&mut self, operand: &Operand) -> Result<Id> {
        let vector = self.float(4);
        let array = |this: &mut Self, base: Id, index: &Index, class: u32| {
            let index = this.index(index)?;
            Ok(this.chain(class, vector, base, &[index]))
        };
        match operand.register {
            Register::Temporary => self
                .temporaries
                .get(operand.number() as usize)
                .copied()
                .ok_or_else(|| Error::Undeclared(format!("r{}", operand.number()))),
            Register::IndexableTemporary => {
                let base = *self
                    .indexable
                    .get(&operand.number())
                    .ok_or_else(|| Error::Undeclared(format!("x{}", operand.number())))?;
                array(self, base, &operand.indices[1], storage::FUNCTION)
            }
            Register::Input if operand.indices.len() == 1 => {
                let base = self.ports.inputs_array;
                array(self, base, &operand.indices[0], storage::PRIVATE)
            }
            Register::Output => {
                let index = operand
                    .indices
                    .last()
                    .ok_or_else(|| Error::UnsupportedOperand("output".to_owned()))?;
                let base = match self.phase {
                    Phase::Fork | Phase::Join => self.ports.patch_array,
                    _ => self.ports.outputs_array,
                };
                array(self, base, index, storage::PRIVATE)
            }
            Register::PatchConstant => {
                let base = self.ports.patch_array;
                array(self, base, &operand.indices[0], storage::PRIVATE)
            }
            Register::ImmediateConstantBuffer => {
                let base = self
                    .immediate_constants
                    .ok_or_else(|| Error::Undeclared("icb".to_owned()))?;
                array(self, base, &operand.indices[0], storage::PRIVATE)
            }
            register => Err(Error::UnsupportedOperand(format!("{register:?}"))),
        }
    }

    fn load_register(&mut self, operand: &Operand) -> Result<Value> {
        let own = |this: &mut Self, name: u32, count: usize| {
            let variable = this.built_in_input(name, Kind::Unsigned, count);
            Ok(this.load_pointer(variable, Kind::Unsigned, count))
        };
        match operand.register {
            Register::PrimitiveId => own(self, built_in::PRIMITIVE_ID, 1),
            Register::ThreadId => own(self, built_in::GLOBAL_INVOCATION_ID, 3),
            Register::ThreadGroupId => own(self, built_in::WORKGROUP_ID, 3),
            Register::ThreadIdInGroup => own(self, built_in::LOCAL_INVOCATION_ID, 3),
            Register::ThreadIndexInGroup => own(self, built_in::LOCAL_INVOCATION_INDEX, 1),
            Register::ControlPointId | Register::GeometryInstanceId => {
                own(self, built_in::INVOCATION_ID, 1)
            }
            Register::ForkInstanceId | Register::JoinInstanceId => {
                let id = self.ports.phase_instance;
                Ok(self.load_pointer(id, Kind::Unsigned, 1))
            }
            Register::CoverageIn => {
                let variable = self.sample_mask(storage::INPUT);
                let (zero, scalar) = (self.number(0), self.kind(Kind::Signed, 1));
                let at = self.chain(storage::INPUT, scalar, variable, &[zero]);
                Ok(self.load_pointer(at, Kind::Signed, 1))
            }
            Register::InnerCoverage => Ok(Value {
                id: self.inner_coverage(),
                kind: Kind::Unsigned,
                count: 1,
            }),
            Register::DomainPoint => {
                let variable = self.built_in_input(built_in::TESS_COORD, Kind::Float, 3);
                Ok(self.load_pointer(variable, Kind::Float, 3))
            }
            Register::Input | Register::InputControlPoint if operand.indices.len() == 2 => {
                self.load_point(operand, false)
            }
            Register::OutputControlPoint => self.load_point(operand, true),
            Register::ConstantBuffer => self.load_constants(operand),
            Register::Depth | Register::DepthGreaterEqual | Register::DepthLessEqual => {
                let depth = self.ports.depth;
                Ok(self.load_pointer(depth, Kind::Float, 1))
            }
            _ => {
                let pointer = self.pointer(operand)?;
                Ok(self.load_pointer(pointer, Kind::Float, 4))
            }
        }
    }

    pub(super) fn load(
        &mut self,
        operand: &Operand,
        places: &[usize],
        kind: Kind,
    ) -> Result<Value> {
        let from: Vec<usize> = places
            .iter()
            .map(|place| usize::from(operand.swizzle[*place]))
            .collect();
        let is_immediate = matches!(
            operand.register,
            Register::Immediate | Register::ImmediateWide
        );
        let mut value = if is_immediate {
            let bits: Vec<u32> = if operand.is_scalar && operand.mask == 1 {
                vec![operand.values[0]; places.len()]
            } else {
                from.iter().map(|place| operand.values[*place]).collect()
            };
            self.constants(kind, &bits)
        } else {
            let raw = self.load_register(operand)?;
            let limit = raw.count - 1;
            let from: Vec<usize> = from.iter().map(|place| (*place).min(limit)).collect();
            let picked = self.pick(raw, &from);
            self.cast(picked, kind)
        };
        if operand.is_absolute {
            value = self.mathematics(math::F_ABS, Kind::Float, value.count, &[value.id]);
        }
        if operand.is_negated {
            let operation = match kind {
                Kind::Float | Kind::Double => op::F_NEGATE,
                _ => op::S_NEGATE,
            };
            value = self.compute(operation, value.kind, value.count, &[value.id]);
        }
        Ok(value)
    }

    pub(super) fn store(&mut self, operand: &Operand, value: Value, saturates: bool) -> Result<()> {
        if operand.register == Register::Null {
            return Ok(());
        }
        let mut value = self.cast(value, Kind::Float);
        if saturates {
            let zero = self.constant(Kind::Float, value.count, 0).id;
            let one = self.constant(Kind::Float, value.count, 1f32.to_bits()).id;
            value = self.mathematics(
                math::N_CLAMP,
                Kind::Float,
                value.count,
                &[value.id, zero, one],
            );
        }
        let special = match operand.register {
            Register::Depth | Register::DepthGreaterEqual | Register::DepthLessEqual => {
                Some(self.ports.depth)
            }
            Register::CoverageOut => Some(self.ports.coverage),
            _ => None,
        };
        if let Some(variable) = special {
            let one = self.pick(value, &[0]);
            self.build.emit(op::STORE, &[variable, one.id]);
            return Ok(());
        }
        let places = operand.places();
        let pointer = self.pointer(operand)?;
        let value = self.spread(value, places.len());
        if places.len() == 4 {
            self.build.emit(op::STORE, &[pointer, value.id]);
            return Ok(());
        }
        let before = self.load_pointer(pointer, Kind::Float, 4);
        let merged = if let [place] = places[..] {
            self.compute(
                op::COMPOSITE_INSERT,
                Kind::Float,
                4,
                &[value.id, before.id, place as u32],
            )
        } else {
            let mut operands = vec![before.id, value.id];
            for place in 0..4 {
                let new = places.iter().position(|wanted| *wanted == place);
                operands.push(new.map_or(place, |index| 4 + index) as u32);
            }
            self.compute(op::VECTOR_SHUFFLE, Kind::Float, 4, &operands)
        };
        self.build.emit(op::STORE, &[pointer, merged.id]);
        Ok(())
    }

    fn load_point(&mut self, operand: &Operand, is_output: bool) -> Result<Value> {
        let vertex = self.index(&operand.indices[0])?;
        self.load_vertex(vertex, operand.last_number(), is_output)
    }

    pub(super) fn register_index(&mut self, operand: &Operand) -> Result<Option<RegisterIndex>> {
        let Some(index) = operand.indices.get(1).filter(|_| self.has_ranges) else {
            return Ok(None);
        };
        Ok(Some(RegisterIndex {
            id: self.index(index)?,
            varies: index.relative.is_some(),
        }))
    }

    fn load_constants(&mut self, operand: &Operand) -> Result<Value> {
        let place = *self
            .constant_buffers
            .get(&operand.number())
            .ok_or_else(|| Error::Undeclared(format!("cb{}", operand.number())))?;
        let row = operand
            .indices
            .last()
            .ok_or_else(|| Error::UnsupportedOperand("constants".to_owned()))?;
        let beyond = row
            .relative
            .as_ref()
            .map(|relative| self.load(relative, &[0], Kind::Unsigned))
            .transpose()?;
        let register = self.register_index(operand)?;
        self.load_row(place, (row.base, beyond.map(|value| value.id)), register)
    }
}
