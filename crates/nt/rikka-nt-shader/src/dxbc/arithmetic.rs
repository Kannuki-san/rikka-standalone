use super::Translator;
use super::decode::Instruction;
use super::opcode::Opcode;
use crate::Result;
use crate::emit::values::{Kind, Value};
use crate::spirv::{Id, capability, decoration, math, op};

#[derive(Clone, Copy)]
enum Way {
    Plain(u16),
    Math(u32),
    Compare(u16),
}

fn simple(opcode: Opcode) -> Option<(Way, Kind, Kind)> {
    use Kind::{Float as F, Signed as S, Unsigned as U};
    use Way::{Compare, Math, Plain};
    Some(match opcode {
        Opcode::Add => (Plain(op::F_ADD), F, F),
        Opcode::Mul => (Plain(op::F_MUL), F, F),
        Opcode::Div => (Plain(op::F_DIV), F, F),
        Opcode::Min => (Math(math::N_MIN), F, F),
        Opcode::Max => (Math(math::N_MAX), F, F),
        Opcode::Frc => (Math(math::FRACT), F, F),
        Opcode::Exp => (Math(math::EXP2), F, F),
        Opcode::Log => (Math(math::LOG2), F, F),
        Opcode::Sqrt => (Math(math::SQRT), F, F),
        Opcode::Rsq => (Math(math::INVERSE_SQRT), F, F),
        Opcode::RoundNe => (Math(math::ROUND_EVEN), F, F),
        Opcode::RoundNi => (Math(math::FLOOR), F, F),
        Opcode::RoundPi => (Math(math::CEIL), F, F),
        Opcode::RoundZ => (Math(math::TRUNC), F, F),
        Opcode::DerivRtx => (Plain(op::DPDX), F, F),
        Opcode::DerivRty => (Plain(op::DPDY), F, F),
        Opcode::DerivRtxCoarse => (Plain(op::DPDX_COARSE), F, F),
        Opcode::DerivRtyCoarse => (Plain(op::DPDY_COARSE), F, F),
        Opcode::DerivRtxFine => (Plain(op::DPDX_FINE), F, F),
        Opcode::DerivRtyFine => (Plain(op::DPDY_FINE), F, F),
        Opcode::Eq => (Compare(op::F_ORD_EQUAL), F, U),
        Opcode::Ne => (Compare(op::F_UNORD_NOT_EQUAL), F, U),
        Opcode::Lt => (Compare(op::F_ORD_LESS_THAN), F, U),
        Opcode::Ge => (Compare(op::F_ORD_GREATER_EQUAL), F, U),
        Opcode::Ieq => (Compare(op::I_EQUAL), U, U),
        Opcode::Ine => (Compare(op::I_NOT_EQUAL), U, U),
        Opcode::Ilt => (Compare(op::S_LESS_THAN), S, U),
        Opcode::Ige => (Compare(op::S_GREATER_EQUAL), S, U),
        Opcode::Ult => (Compare(op::U_LESS_THAN), U, U),
        Opcode::Uge => (Compare(op::U_GREATER_EQUAL), U, U),
        Opcode::Iadd => (Plain(op::I_ADD), U, U),
        Opcode::Ineg => (Plain(op::S_NEGATE), S, S),
        Opcode::Imax => (Math(math::S_MAX), S, S),
        Opcode::Imin => (Math(math::S_MIN), S, S),
        Opcode::Umax => (Math(math::U_MAX), U, U),
        Opcode::Umin => (Math(math::U_MIN), U, U),
        Opcode::And => (Plain(op::BITWISE_AND), U, U),
        Opcode::Or => (Plain(op::BITWISE_OR), U, U),
        Opcode::Xor => (Plain(op::BITWISE_XOR), U, U),
        Opcode::Not => (Plain(op::NOT), U, U),
        Opcode::Itof => (Plain(op::CONVERT_S_TO_F), S, F),
        Opcode::Utof => (Plain(op::CONVERT_U_TO_F), U, F),
        Opcode::Countbits => (Plain(op::BIT_COUNT), U, U),
        Opcode::Bfrev => (Plain(op::BIT_REVERSE), U, U),
        Opcode::FirstbitLo => (Math(math::FIND_LSB), U, U),
        _ => return None,
    })
}

fn wide(opcode: Opcode) -> Option<(Way, usize)> {
    Some(match opcode {
        Opcode::Dadd => (Way::Plain(op::F_ADD), 2),
        Opcode::Dmul => (Way::Plain(op::F_MUL), 2),
        Opcode::Ddiv => (Way::Plain(op::F_DIV), 2),
        Opcode::Dmin => (Way::Math(math::N_MIN), 2),
        Opcode::Dmax => (Way::Math(math::N_MAX), 2),
        Opcode::Dfma => (Way::Math(math::FMA), 3),
        Opcode::Deq => (Way::Compare(op::F_ORD_EQUAL), 2),
        Opcode::Dne => (Way::Compare(op::F_UNORD_NOT_EQUAL), 2),
        Opcode::Dlt => (Way::Compare(op::F_ORD_LESS_THAN), 2),
        Opcode::Dge => (Way::Compare(op::F_ORD_GREATER_EQUAL), 2),
        _ => return None,
    })
}

impl Translator<'_> {
    pub(super) fn arithmetic(&mut self, instruction: &Instruction) -> Result<bool> {
        let operands = &instruction.operands;
        if let Some((way, from, to)) = simple(instruction.opcode) {
            if matches!(
                instruction.opcode,
                Opcode::DerivRtxCoarse
                    | Opcode::DerivRtyCoarse
                    | Opcode::DerivRtxFine
                    | Opcode::DerivRtyFine
            ) {
                self.build.capability(capability::DERIVATIVE_CONTROL);
            }
            let places = operands[0].places();
            let mut sources = Vec::with_capacity(operands.len() - 1);
            for operand in &operands[1..] {
                sources.push(self.load(operand, &places, from)?.id);
            }
            let value = self.apply(way, to, places.len(), &sources);
            self.keep_exact(instruction, value);
            self.store(&operands[0], value, instruction.saturates())?;
            return Ok(true);
        }
        if let Some((way, _)) = wide(instruction.opcode) {
            self.wide(instruction, way)?;
            return Ok(true);
        }
        self.special(instruction)
    }

    fn keep_exact(&mut self, instruction: &Instruction, value: Value) {
        if instruction.is_precise() && value.kind == Kind::Float {
            self.build
                .decorate(value.id, decoration::NO_CONTRACTION, &[]);
        }
    }

    fn apply(&mut self, way: Way, to: Kind, count: usize, sources: &[Id]) -> Value {
        match way {
            Way::Plain(operation) => self.compute(operation, to, count, sources),
            Way::Math(function) => self.mathematics(function, to, count, sources),
            Way::Compare(operation) => {
                let holds = self.compute(operation, Kind::Bool, count, sources);
                self.mask(holds)
            }
        }
    }

    fn load_wide(
        &mut self,
        instruction: &Instruction,
        index: usize,
        count: usize,
    ) -> Result<Value> {
        let operand = &instruction.operands[index];
        let mut plain = operand.clone();
        (plain.is_negated, plain.is_absolute) = (false, false);
        let mut parts = Vec::new();
        for number in 0..count {
            let halves = self.load(&plain, &[number * 2, number * 2 + 1], Kind::Unsigned)?;
            parts.push(self.compute(op::BITCAST, Kind::Double, 1, &[halves.id]));
        }
        let mut value = self.join(&parts);
        if operand.is_absolute {
            value = self.mathematics(math::F_ABS, Kind::Double, count, &[value.id]);
        }
        if operand.is_negated {
            value = self.compute(op::F_NEGATE, Kind::Double, count, &[value.id]);
        }
        Ok(value)
    }

    fn store_wide(&mut self, instruction: &Instruction, value: Value) -> Result<()> {
        let mut parts = Vec::new();
        for place in 0..value.count {
            let one = self.pick(value, &[place]);
            parts.push(self.compute(op::BITCAST, Kind::Unsigned, 2, &[one.id]));
        }
        let joined = self.join(&parts);
        self.store(&instruction.operands[0], joined, false)
    }

    fn wide(&mut self, instruction: &Instruction, way: Way) -> Result<()> {
        let places = instruction.operands[0].places().len();
        let is_comparison = matches!(way, Way::Compare(_));
        let count = if is_comparison { places } else { places / 2 }.clamp(1, 2);
        let mut sources = Vec::new();
        for index in 1..instruction.operands.len() {
            sources.push(self.load_wide(instruction, index, count)?.id);
        }
        let kind = if is_comparison {
            Kind::Unsigned
        } else {
            Kind::Double
        };
        let value = self.apply(way, kind, count, &sources);
        if is_comparison {
            self.store(&instruction.operands[0], value, false)
        } else {
            self.store_wide(instruction, value)
        }
    }

    fn convert_to_integer(&mut self, value: Value, kind: Kind) -> Value {
        const LARGEST_SIGNED: f32 = 2_147_483_520.0;
        const LARGEST_UNSIGNED: f32 = 4_294_967_040.0;
        let (low, high, operation) = if kind == Kind::Signed {
            (-2_147_483_648.0, LARGEST_SIGNED, op::CONVERT_F_TO_S)
        } else {
            (0.0, LARGEST_UNSIGNED, op::CONVERT_F_TO_U)
        };
        let count = value.count;
        let low: f32 = low;
        let (low, high) = (
            self.constant(Kind::Float, count, low.to_bits()).id,
            self.constant(Kind::Float, count, high.to_bits()).id,
        );
        let within = self.mathematics(math::N_CLAMP, Kind::Float, count, &[value.id, low, high]);
        let integer = self.compute(operation, kind, count, &[within.id]);
        if kind == Kind::Unsigned {
            return integer;
        }
        let is_number = self.compute(op::F_ORD_EQUAL, Kind::Bool, count, &[value.id, value.id]);
        let zero = self.constant(kind, count, 0).id;
        self.compute(op::SELECT, kind, count, &[is_number.id, integer.id, zero])
    }

    #[allow(clippy::too_many_lines)]
    fn special(&mut self, instruction: &Instruction) -> Result<bool> {
        let operands = &instruction.operands;
        let saturates = instruction.saturates();
        let places = operands
            .first()
            .map(super::decode::Operand::places)
            .unwrap_or_default();
        let count = places.len();
        match instruction.opcode {
            Opcode::Nop | Opcode::Dmov | Opcode::Mov => {
                if let [to, from] = &operands[..] {
                    let kind = if from.is_negated || from.is_absolute || saturates {
                        Kind::Float
                    } else {
                        Kind::Unsigned
                    };
                    let value = self.load(from, &places, kind)?;
                    self.store(to, value, saturates)?;
                }
            }
            Opcode::Movc => {
                let condition = self.load(&operands[1], &places, Kind::Unsigned)?;
                let condition = self.is_nonzero(condition);
                let yes = self.load(&operands[2], &places, Kind::Float)?;
                let no = self.load(&operands[3], &places, Kind::Float)?;
                let value = self.compute(
                    op::SELECT,
                    Kind::Float,
                    count,
                    &[condition.id, yes.id, no.id],
                );
                self.store(&operands[0], value, saturates)?;
            }
            Opcode::Dmovc => {
                let count = count / 2;
                let condition: Vec<usize> = (0..count).collect();
                let condition = self.load(&operands[1], &condition, Kind::Unsigned)?;
                let condition = self.is_nonzero(condition);
                let yes = self.load_wide(instruction, 2, count)?;
                let no = self.load_wide(instruction, 3, count)?;
                let value = self.compute(
                    op::SELECT,
                    Kind::Double,
                    count,
                    &[condition.id, yes.id, no.id],
                );
                self.store_wide(instruction, value)?;
            }
            Opcode::Swapc => {
                let kind = Kind::Float;
                let places = operands[0].places();
                let condition = self.load(&operands[2], &places, Kind::Unsigned)?;
                let condition = self.is_nonzero(condition);
                let first = self.load(&operands[3], &places, kind)?;
                let second = self.load(&operands[4], &places, kind)?;
                let one = [condition.id, second.id, first.id];
                let other = [condition.id, first.id, second.id];
                let one = self.compute(op::SELECT, kind, count, &one);
                let other = self.compute(op::SELECT, kind, count, &other);
                self.store(&operands[0], one, saturates)?;
                self.store(&operands[1], other, saturates)?;
            }
            Opcode::Mad => {
                let a = self.load(&operands[1], &places, Kind::Float)?;
                let b = self.load(&operands[2], &places, Kind::Float)?;
                let c = self.load(&operands[3], &places, Kind::Float)?;
                let product = self.compute(op::F_MUL, Kind::Float, count, &[a.id, b.id]);
                self.keep_exact(instruction, product);
                let value = self.compute(op::F_ADD, Kind::Float, count, &[product.id, c.id]);
                self.keep_exact(instruction, value);
                self.store(&operands[0], value, saturates)?;
            }
            Opcode::Imad | Opcode::Umad => {
                let a = self.load(&operands[1], &places, Kind::Unsigned)?;
                let b = self.load(&operands[2], &places, Kind::Unsigned)?;
                let c = self.load(&operands[3], &places, Kind::Unsigned)?;
                let product = self.compute(op::I_MUL, Kind::Unsigned, count, &[a.id, b.id]);
                let value = self.compute(op::I_ADD, Kind::Unsigned, count, &[product.id, c.id]);
                self.store(&operands[0], value, false)?;
            }
            Opcode::Msad => {
                let reference = self.load(&operands[1], &places, Kind::Unsigned)?;
                let source = self.load(&operands[2], &places, Kind::Unsigned)?;
                let sum = self.load(&operands[3], &places, Kind::Unsigned)?;
                let value = self.differences(reference, source, sum, count);
                self.store(&operands[0], value, false)?;
            }
            Opcode::Rcp => {
                let value = self.load(&operands[1], &places, Kind::Float)?;
                let one = self.constant(Kind::Float, count, 1f32.to_bits());
                let value = self.compute(op::F_DIV, Kind::Float, count, &[one.id, value.id]);
                self.store(&operands[0], value, saturates)?;
            }
            Opcode::Drcp => {
                let value = self.load_wide(instruction, 1, count / 2)?;
                let scalar = self.kind(Kind::Double, 1);
                let bits = 1f64.to_bits();
                let one =
                    self.build
                        .constant(op::CONSTANT, scalar, &[bits as u32, (bits >> 32) as u32]);
                let one = self.spread(
                    Value {
                        id: one,
                        kind: Kind::Double,
                        count: 1,
                    },
                    count / 2,
                );
                let value = self.compute(op::F_DIV, Kind::Double, count / 2, &[one.id, value.id]);
                self.store_wide(instruction, value)?;
            }
            Opcode::Dp2 | Opcode::Dp3 | Opcode::Dp4 => {
                let len = match instruction.opcode {
                    Opcode::Dp2 => 2,
                    Opcode::Dp3 => 3,
                    _ => 4,
                };
                let all: Vec<usize> = (0..len).collect();
                let a = self.load(&operands[1], &all, Kind::Float)?;
                let b = self.load(&operands[2], &all, Kind::Float)?;
                let value = self.compute(op::DOT, Kind::Float, 1, &[a.id, b.id]);
                self.keep_exact(instruction, value);
                self.store(&operands[0], value, saturates)?;
            }
            Opcode::Ftoi | Opcode::Ftou => {
                let kind = if instruction.opcode == Opcode::Ftoi {
                    Kind::Signed
                } else {
                    Kind::Unsigned
                };
                let value = self.load(&operands[1], &places, Kind::Float)?;
                let value = self.convert_to_integer(value, kind);
                self.store(&operands[0], value, false)?;
            }
            Opcode::Ishl | Opcode::Ishr | Opcode::Ushr => {
                let operation = match instruction.opcode {
                    Opcode::Ishl => op::SHIFT_LEFT_LOGICAL,
                    Opcode::Ishr => op::SHIFT_RIGHT_ARITHMETIC,
                    _ => op::SHIFT_RIGHT_LOGICAL,
                };
                let value = self.load(&operands[1], &places, Kind::Unsigned)?;
                let by = self.load(&operands[2], &places, Kind::Unsigned)?;
                let by = self.low_bits(by);
                let value = self.compute(operation, Kind::Unsigned, count, &[value.id, by.id]);
                self.store(&operands[0], value, false)?;
            }
            Opcode::Imul | Opcode::Umul
                if operands[0].register == super::decode::Register::Null =>
            {
                let places = operands[1].places();
                let a = self.load(&operands[2], &places, Kind::Unsigned)?;
                let b = self.load(&operands[3], &places, Kind::Unsigned)?;
                let factors = [a.id, b.id];
                let low = self.compute(op::I_MUL, Kind::Unsigned, places.len(), &factors);
                self.store(&operands[1], low, false)?;
            }
            Opcode::Imul | Opcode::Umul => {
                let places = if operands[0].places().is_empty() {
                    operands[1].places()
                } else {
                    operands[0].places()
                };
                let (operation, kind) = if instruction.opcode == Opcode::Imul {
                    (op::S_MUL_EXTENDED, Kind::Signed)
                } else {
                    (op::U_MUL_EXTENDED, Kind::Unsigned)
                };
                let a = self.load(&operands[2], &places, kind)?;
                let b = self.load(&operands[3], &places, kind)?;
                let (low, high) = self.pair(operation, kind, &[a, b]);
                self.store(&operands[0], high, false)?;
                self.store(&operands[1], low, false)?;
            }
            Opcode::Uaddc | Opcode::Usubb => {
                let operation = if instruction.opcode == Opcode::Uaddc {
                    op::I_ADD_CARRY
                } else {
                    op::I_SUB_BORROW
                };
                let a = self.load(&operands[2], &places, Kind::Unsigned)?;
                let b = self.load(&operands[3], &places, Kind::Unsigned)?;
                let (value, carry) = self.pair(operation, Kind::Unsigned, &[a, b]);
                self.store(&operands[0], value, false)?;
                self.store(&operands[1], carry, false)?;
            }
            Opcode::Udiv => {
                let mut results = Vec::new();
                for (index, operation) in [(0, op::U_DIV), (1, op::U_MOD)] {
                    let places = operands[index].places();
                    if operands[index].register == super::decode::Register::Null {
                        continue;
                    }
                    let count = places.len();
                    let a = self.load(&operands[2], &places, Kind::Unsigned)?;
                    let b = self.load(&operands[3], &places, Kind::Unsigned)?;
                    let holds = self.is_nonzero(b);
                    let one = self.constant(Kind::Unsigned, count, 1).id;
                    let by =
                        self.compute(op::SELECT, Kind::Unsigned, count, &[holds.id, b.id, one]);
                    let value = self.compute(operation, Kind::Unsigned, count, &[a.id, by.id]);
                    let all = self.constant(Kind::Unsigned, count, u32::MAX).id;
                    let value = self.compute(
                        op::SELECT,
                        Kind::Unsigned,
                        count,
                        &[holds.id, value.id, all],
                    );
                    results.push((index, value));
                }
                for (index, value) in results {
                    self.store(&operands[index], value, false)?;
                }
            }
            Opcode::Sincos => {
                let mut results = Vec::new();
                for (index, function) in [(0, math::SIN), (1, math::COS)] {
                    if operands[index].register == super::decode::Register::Null {
                        continue;
                    }
                    let places = operands[index].places();
                    let angle = self.load(&operands[2], &places, Kind::Float)?;
                    let value = self.mathematics(function, Kind::Float, places.len(), &[angle.id]);
                    results.push((index, value));
                }
                for (index, value) in results {
                    self.store(&operands[index], value, saturates)?;
                }
            }
            Opcode::FirstbitHi | Opcode::FirstbitShi => {
                let (function, kind) = if instruction.opcode == Opcode::FirstbitHi {
                    (math::FIND_U_MSB, Kind::Unsigned)
                } else {
                    (math::FIND_S_MSB, Kind::Signed)
                };
                let value = self.load(&operands[1], &places, kind)?;
                let bit = self.mathematics(function, Kind::Unsigned, count, &[value.id]);
                let highest = self.constant(Kind::Unsigned, count, 31).id;
                let from_top = self.compute(op::I_SUB, Kind::Unsigned, count, &[highest, bit.id]);
                let none = self.constant(Kind::Unsigned, count, u32::MAX).id;
                let is_found = self.compute(op::I_NOT_EQUAL, Kind::Bool, count, &[bit.id, none]);
                let value = self.compute(
                    op::SELECT,
                    Kind::Unsigned,
                    count,
                    &[is_found.id, from_top.id, none],
                );
                self.store(&operands[0], value, false)?;
            }
            Opcode::Ubfe | Opcode::Ibfe | Opcode::Bfi => {
                self.bit_field(instruction, &places)?;
            }
            Opcode::F32tof16 | Opcode::F16tof32 => {
                let packs = instruction.opcode == Opcode::F32tof16;
                let kind = if packs { Kind::Float } else { Kind::Unsigned };
                let value = self.load(&operands[1], &places, kind)?;
                let mut parts = Vec::new();
                for place in 0..count {
                    let one = self.pick(value, &[place]);
                    parts.push(if packs {
                        let zero = self.constant(Kind::Float, 1, 0);
                        let both = self.join(&[one, zero]);
                        self.mathematics(math::PACK_HALF, Kind::Unsigned, 1, &[both.id])
                    } else {
                        let both = self.mathematics(math::UNPACK_HALF, Kind::Float, 2, &[one.id]);
                        self.pick(both, &[0])
                    });
                }
                let value = self.join(&parts);
                self.store(&operands[0], value, false)?;
            }
            Opcode::Dtof => {
                let value = self.load_wide(instruction, 1, count.min(2))?;
                let value = self.compute(op::F_CONVERT, Kind::Float, value.count, &[value.id]);
                self.store(&operands[0], value, saturates)?;
            }
            Opcode::Dtoi | Opcode::Dtou => {
                let (operation, kind) = if instruction.opcode == Opcode::Dtoi {
                    (op::CONVERT_F_TO_S, Kind::Signed)
                } else {
                    (op::CONVERT_F_TO_U, Kind::Unsigned)
                };
                let value = self.load_wide(instruction, 1, count.min(2))?;
                let value = self.compute(operation, kind, value.count, &[value.id]);
                self.store(&operands[0], value, false)?;
            }
            Opcode::Ftod | Opcode::Itod | Opcode::Utod => {
                let (operation, kind) = match instruction.opcode {
                    Opcode::Ftod => (op::F_CONVERT, Kind::Float),
                    Opcode::Itod => (op::CONVERT_S_TO_F, Kind::Signed),
                    _ => (op::CONVERT_U_TO_F, Kind::Unsigned),
                };
                let places: Vec<usize> = (0..count / 2).collect();
                let value = self.load(&operands[1], &places, kind)?;
                let value = self.compute(operation, Kind::Double, value.count, &[value.id]);
                self.store_wide(instruction, value)?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn low_bits(&mut self, value: Value) -> Value {
        let mask = self.constant(Kind::Unsigned, value.count, 31).id;
        self.compute(
            op::BITWISE_AND,
            Kind::Unsigned,
            value.count,
            &[value.id, mask],
        )
    }

    fn pair(&mut self, operation: u16, kind: Kind, sources: &[Value; 2]) -> (Value, Value) {
        let count = sources[0].count;
        let part = self.kind(kind, count);
        let both = self.build.kind(op::TYPE_STRUCT, &[part, part]);
        let id = self
            .build
            .value(operation, both, &[sources[0].id, sources[1].id]);
        (
            self.compute(op::COMPOSITE_EXTRACT, kind, count, &[id, 0]),
            self.compute(op::COMPOSITE_EXTRACT, kind, count, &[id, 1]),
        )
    }

    fn differences(&mut self, reference: Value, source: Value, sum: Value, count: usize) -> Value {
        const BYTES: u32 = 4;
        const BYTE_BITS: u32 = 8;
        let kind = Kind::Unsigned;
        let zero = self.constant(kind, count, 0);
        let width = self.number(BYTE_BITS);
        let mut sum = sum;
        for byte in 0..BYTES {
            let start = self.number(byte * BYTE_BITS);
            let part = |this: &mut Self, whole: Value| {
                let from = [whole.id, start, width];
                this.compute(op::BIT_FIELD_U_EXTRACT, kind, count, &from)
            };
            let (expected, found) = (part(self, reference), part(self, source));
            let both = [expected.id, found.id];
            let most = self.mathematics(math::U_MAX, kind, count, &both);
            let least = self.mathematics(math::U_MIN, kind, count, &both);
            let apart = self.compute(op::I_SUB, kind, count, &[most.id, least.id]);
            let counts = self.is_nonzero(expected);
            let apart = self.compute(op::SELECT, kind, count, &[counts.id, apart.id, zero.id]);
            sum = self.compute(op::I_ADD, kind, count, &[sum.id, apart.id]);
        }
        sum
    }

    fn bit_field(&mut self, instruction: &Instruction, places: &[usize]) -> Result<()> {
        let operands = &instruction.operands;
        let mut parts = Vec::new();
        for place in places {
            let width = self.load(&operands[1], &[*place], Kind::Unsigned)?;
            let width = self.low_bits(width);
            let offset = self.load(&operands[2], &[*place], Kind::Unsigned)?;
            let offset = self.low_bits(offset);
            let highest = self.number(32);
            let room = self.compute(op::I_SUB, Kind::Unsigned, 1, &[highest, offset.id]);
            let width = self.mathematics(math::U_MIN, Kind::Unsigned, 1, &[width.id, room.id]);
            let value = self.load(&operands[3], &[*place], Kind::Unsigned)?;
            parts.push(match instruction.opcode {
                Opcode::Ubfe => self.compute(
                    op::BIT_FIELD_U_EXTRACT,
                    Kind::Unsigned,
                    1,
                    &[value.id, offset.id, width.id],
                ),
                Opcode::Ibfe => {
                    let value = self.cast(value, Kind::Signed);
                    self.compute(
                        op::BIT_FIELD_S_EXTRACT,
                        Kind::Signed,
                        1,
                        &[value.id, offset.id, width.id],
                    )
                }
                _ => {
                    let base = self.load(&operands[4], &[*place], Kind::Unsigned)?;
                    self.compute(
                        op::BIT_FIELD_INSERT,
                        Kind::Unsigned,
                        1,
                        &[base.id, value.id, offset.id, width.id],
                    )
                }
            });
        }
        let value = self.join(&parts);
        self.store(&operands[0], value, false)
    }
}
