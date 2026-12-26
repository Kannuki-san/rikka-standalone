use super::decode::{File, Instruction, Operand, op as code};
use super::machine::Machine;
use super::unknown;
use crate::Result;
use crate::emit::values::{Kind, Value};
use crate::spirv::{Id, math, op};

pub(super) fn comparison(control: u8) -> Result<u16> {
    Ok(match control & 7 {
        1 => op::F_ORD_GREATER_THAN,
        2 => op::F_ORD_EQUAL,
        3 => op::F_ORD_GREATER_EQUAL,
        4 => op::F_ORD_LESS_THAN,
        5 => op::F_UNORD_NOT_EQUAL,
        6 => op::F_ORD_LESS_EQUAL,
        control => return Err(unknown(format!("comparison {control}"))),
    })
}

impl Machine<'_> {
    pub(super) fn compute(&mut self, instruction: &Instruction) -> Result<bool> {
        let Some(to) = &instruction.to else {
            return Ok(false);
        };
        let from = &instruction.from;
        let all = |machine: &mut Self, index: usize| machine.load_all(source(from, index)?);
        let one = |machine: &mut Self, index: usize| machine.load_one(source(from, index)?);
        let value = match instruction.op {
            code::MOV if to.file == File::Address && !self.is_pixel() => {
                let value = all(self, 0)?;
                self.address(value, math::FLOOR)
            }
            code::MOVA => {
                let value = all(self, 0)?;
                self.address(value, math::ROUND_EVEN)
            }
            code::MOV => all(self, 0)?,
            code::ADD => {
                let (a, b) = (all(self, 0)?, all(self, 1)?);
                self.add(a, b)
            }
            code::SUB => {
                let (a, b) = (all(self, 0)?, all(self, 1)?);
                self.sub(a, b)
            }
            code::MUL => {
                let (a, b) = (all(self, 0)?, all(self, 1)?);
                self.mul(a, b)
            }
            code::MAD => {
                let (a, b, c) = (all(self, 0)?, all(self, 1)?, all(self, 2)?);
                let product = self.mul(a, b);
                self.add(product, c)
            }
            code::MIN => {
                let (a, b) = (all(self, 0)?, all(self, 1)?);
                self.min(a, b)
            }
            code::MAX => {
                let (a, b) = (all(self, 0)?, all(self, 1)?);
                self.max(a, b)
            }
            code::ABS => {
                let value = all(self, 0)?;
                self.by(math::F_ABS, value)
            }
            code::FRC => {
                let value = all(self, 0)?;
                self.by(math::FRACT, value)
            }
            code::RCP => {
                let value = one(self, 0)?;
                self.reciprocal(value)
            }
            code::RSQ => {
                let value = one(self, 0)?;
                self.inverse_root(value)
            }
            code::EXP => {
                let value = one(self, 0)?;
                self.power_of_two(value)
            }
            code::EXPP if self.version.0 >= 2 => {
                let value = one(self, 0)?;
                self.power_of_two(value)
            }
            code::EXPP => self.old_power(instruction)?,
            code::LOG | code::LOGP => {
                let value = one(self, 0)?;
                self.logarithm(value)
            }
            code::POW => {
                let (base, exponent) = (one(self, 0)?, one(self, 1)?);
                self.power(base, exponent)
            }
            code::DP3 => self.dot_of(from, 3)?,
            code::DP4 => self.dot_of(from, 4)?,
            code::DP2ADD => {
                let product = self.dot_of(from, 2)?;
                let sum = one(self, 2)?;
                self.add(product, sum)
            }
            code::CRS => {
                let mut part = |index: usize, places: [usize; 3]| {
                    let operand = source(from, index)?;
                    self.load(operand, &places)
                };
                let (a, b) = (part(0, [1, 2, 0])?, part(1, [2, 0, 1])?);
                let (c, d) = (part(0, [2, 0, 1])?, part(1, [1, 2, 0])?);
                let (first, second) = (self.mul(a, b), self.mul(c, d));
                let value = self.sub(first, second);
                self.padded(value)
            }
            code::NRM => {
                let value = all(self, 0)?;
                let direction = self.parts(value, &[0, 1, 2]);
                let square = self.dot(direction, direction);
                let scale = self.inverse_root(square);
                self.mul(value, scale)
            }
            code::LRP => {
                let (share, a, b) = (all(self, 0)?, all(self, 1)?, all(self, 2)?);
                self.mix(share, a, b)
            }
            code::SLT => self.decide(instruction, op::F_ORD_LESS_THAN)?,
            code::SGE => self.decide(instruction, op::F_ORD_GREATER_EQUAL)?,
            code::SGN => {
                let value = all(self, 0)?;
                let zero = self.number(0.0, 4);
                let (one, other) = (self.number(1.0, 4), self.number(-1.0, 4));
                let is_above = self.compare(op::F_ORD_GREATER_THAN, value, zero);
                let is_below = self.compare(op::F_ORD_LESS_THAN, value, zero);
                let below = self.choose(is_below, other, zero);
                self.choose(is_above, one, below)
            }
            code::CMP => {
                let (value, a, b) = (all(self, 0)?, all(self, 1)?, all(self, 2)?);
                let zero = self.number(0.0, 4);
                let is_above = self.compare(op::F_ORD_GREATER_EQUAL, value, zero);
                self.choose(is_above, a, b)
            }
            code::CND => {
                let value = if self.version < (1, 4) {
                    one(self, 0)?
                } else {
                    all(self, 0)?
                };
                let (a, b) = (all(self, 1)?, all(self, 2)?);
                let half = self.number(0.5, value.count);
                let is_above = self.compare(op::F_ORD_GREATER_THAN, value, half);
                self.choose(is_above, a, b)
            }
            code::SINCOS => {
                let value = one(self, 0)?;
                let (cosine, sine) = (self.by(math::COS, value), self.by(math::SIN, value));
                let nothing = self.number(0.0, 2);
                self.join(&[cosine, sine, nothing])
            }
            code::LIT => {
                let value = all(self, 0)?;
                self.lit(value)
            }
            code::DST => {
                let (a, b) = (all(self, 0)?, all(self, 1)?);
                let one = self.number(1.0, 1);
                let (ay, by) = (self.part(a, 1), self.part(b, 1));
                let y = self.mul(ay, by);
                let (z, w) = (self.part(a, 2), self.part(b, 3));
                self.join(&[one, y, z, w])
            }
            code::DSX | code::DSY => {
                let value = all(self, 0)?;
                let operation = if instruction.op == code::DSX {
                    op::DPDX
                } else {
                    op::DPDY
                };
                self.emit.compute(operation, Kind::Float, 4, &[value.id])
            }
            code::M4X4 => self.matrix(from, 4, 4)?,
            code::M4X3 => self.matrix(from, 4, 3)?,
            code::M3X4 => self.matrix(from, 3, 4)?,
            code::M3X3 => self.matrix(from, 3, 3)?,
            code::M3X2 => self.matrix(from, 3, 2)?,
            code::SETP => {
                let (a, b) = (all(self, 0)?, all(self, 1)?);
                self.compare(comparison(instruction.control)?, a, b)
            }
            _ => return Ok(false),
        };
        self.store(to, value, instruction.predicate.as_ref())?;
        Ok(true)
    }

    fn address(&mut self, value: Value, round: u32) -> Value {
        let value = self.by(round, value);
        self.emit
            .compute(op::CONVERT_F_TO_S, Kind::Signed, value.count, &[value.id])
    }

    pub(super) fn reciprocal(&mut self, value: Value) -> Value {
        let one = self.number(1.0, value.count);
        let inverse = self.div(one, value);
        let (least, most) = (
            self.number(f32::MIN, value.count),
            self.number(f32::MAX, value.count),
        );
        let bounds: [Id; 3] = [inverse.id, least.id, most.id];
        self.emit
            .mathematics(math::N_CLAMP, Kind::Float, value.count, &bounds)
    }

    pub(super) fn padded(&mut self, value: Value) -> Value {
        let one = self.number(1.0, 1);
        self.join(&[value, one])
    }

    fn dot_of(&mut self, from: &[Operand], count: usize) -> Result<Value> {
        let places: Vec<usize> = (0..count).collect();
        let a = self.load(source(from, 0)?, &places)?;
        let b = self.load(source(from, 1)?, &places)?;
        Ok(self.dot(a, b))
    }

    fn decide(&mut self, instruction: &Instruction, operation: u16) -> Result<Value> {
        let a = self.load_all(source(&instruction.from, 0)?)?;
        let b = self.load_all(source(&instruction.from, 1)?)?;
        let holds = self.compare(operation, a, b);
        let (one, zero) = (self.number(1.0, 4), self.number(0.0, 4));
        Ok(self.choose(holds, one, zero))
    }

    fn matrix(&mut self, from: &[Operand], columns: usize, rows: u32) -> Result<Value> {
        let places: Vec<usize> = (0..columns).collect();
        let vector = self.load(source(from, 0)?, &places)?;
        let first = source(from, 1)?;
        let mut products = Vec::new();
        for row in 0..4 {
            products.push(if row < rows {
                let operand = Operand {
                    number: first.number + row,
                    ..first.clone()
                };
                let row = self.load(&operand, &places)?;
                self.dot(vector, row)
            } else {
                self.number(0.0, 1)
            });
        }
        Ok(self.join(&products))
    }

    fn old_power(&mut self, instruction: &Instruction) -> Result<Value> {
        let value = self.load_one(source(&instruction.from, 0)?)?;
        let floor = self.by(math::FLOOR, value);
        let whole = self.power_of_two(floor);
        let rest = self.sub(value, floor);
        let power = self.power_of_two(value);
        let one = self.number(1.0, 1);
        Ok(self.join(&[whole, rest, power, one]))
    }

    fn lit(&mut self, value: Value) -> Value {
        const MOST: f32 = 127.996_1;
        let (zero, one) = (self.number(0.0, 1), self.number(1.0, 1));
        let (x, y, w) = (
            self.part(value, 0),
            self.part(value, 1),
            self.part(value, 3),
        );
        let (least, most) = (self.number(-MOST, 1), self.number(MOST, 1));
        let exponent = self.max(w, least);
        let exponent = self.min(exponent, most);
        let diffuse = self.max(x, zero);
        let base = self.max(y, zero);
        let power = self.power(base, exponent);
        let is_lit = self.compare(op::F_ORD_GREATER_THAN, x, zero);
        let faces = self.compare(op::F_ORD_GREATER_THAN, y, zero);
        let is_shiny = self
            .emit
            .compute(op::LOGICAL_AND, Kind::Bool, 1, &[is_lit.id, faces.id]);
        let specular = self.choose(is_shiny, power, zero);
        self.join(&[one, diffuse, specular, one])
    }
}

pub(super) fn source(from: &[Operand], index: usize) -> Result<&Operand> {
    from.get(index).ok_or(crate::Error::Truncated)
}
