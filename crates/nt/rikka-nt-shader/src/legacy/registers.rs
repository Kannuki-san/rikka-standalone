use super::decode::{Code, File, Operand, Semantic, modifier, op as code, semantic_of, usage};
use super::machine::{Machine, OWN, STATE, Variable};
use super::{PixelState, Shape, environment, location_of, unknown};
use crate::Result;
use crate::emit::values::{Kind, Value};
use crate::spirv::{math, op};

const WHOLE: [usize; 4] = [0, 1, 2, 3];

impl Machine<'_> {
    pub(super) fn run(
        &mut self,
        bytecode: &Code,
        shapes: &[Shape],
        pixel: Option<&PixelState>,
    ) -> Result<()> {
        self.version = bytecode.version();
        for instruction in bytecode.instructions() {
            let Some(to) = &instruction.to else {
                continue;
            };
            match instruction.op {
                code::DCL => self.declare(to, instruction.words[0]),
                code::DEF | code::DEFI => {
                    let mut row = [0; 4];
                    row.copy_from_slice(&instruction.words);
                    self.definitions.insert((to.file, to.number), row);
                }
                code::DEFB => {
                    let row = [instruction.words[0]; 4];
                    self.definitions.insert((to.file, to.number), row);
                }
                _ => {}
            }
        }
        if pixel.is_some() && self.version.0 < 3 {
            self.take_colors();
        }
        self.shapes(shapes);
        self.translate_all(bytecode.instructions())
    }

    fn declare(&mut self, to: &Operand, word: u32) {
        let semantic = semantic_of(word);
        let key = (to.file, to.number);
        match to.file {
            File::Input if self.is_pixel() => {
                if self.version.0 >= 3 {
                    let value = self.input(semantic, to.is_centroid);
                    self.keep(key, value);
                }
            }
            File::Address if self.is_pixel() => {
                let coordinates = Semantic {
                    usage: usage::COORDINATES,
                    index: to.number,
                };
                let value = self.input(coordinates, to.is_centroid);
                self.keep(key, value);
            }
            File::Input => {
                let value = self.attribute(to.number);
                self.keep(key, value);
            }
            File::Output => {
                let variable = match (semantic.usage, semantic.index) {
                    (usage::POSITION | usage::TRANSFORMED_POSITION, 0) => self.position_output(),
                    (usage::POINT_SIZE, _) => self.point_size_output(),
                    _ => self.output(location_of(semantic)),
                };
                self.variables.insert(key, variable);
            }
            File::Sampler => self.declare_sampler(to.number, word),
            _ => {}
        }
    }

    fn take_colors(&mut self) {
        for index in 0..2 {
            let color = Semantic {
                usage: usage::COLOR,
                index,
            };
            let value = self.input(color, false);
            self.keep((File::Input, index), value);
        }
    }

    fn keep(&mut self, key: (File, u32), value: Value) {
        let variable = self.variable(value.kind, value.count);
        self.set(variable, value);
        self.variables.insert(key, variable);
    }

    pub(super) fn register(&mut self, file: File, number: u32) -> Variable {
        if let Some(known) = self.variables.get(&(file, number)) {
            return *known;
        }
        let is_pixel = self.is_pixel();
        let variable = match file {
            File::Address if !is_pixel => self.variable(Kind::Signed, 4),
            File::Loop => self.variable(Kind::Signed, 1),
            File::Predicate => self.variable(Kind::Bool, 4),
            File::RasterOutput => match number {
                0 => self.position_output(),
                1 => self.output(location_of(Semantic {
                    usage: usage::FOG,
                    index: 0,
                })),
                _ => self.point_size_output(),
            },
            File::ColorOutput => self.output(number),
            File::Output => self.output(location_of(Semantic {
                usage: usage::COORDINATES,
                index: number,
            })),
            File::Address => {
                let coordinates = Semantic {
                    usage: usage::COORDINATES,
                    index: number,
                };
                let value = self.input(coordinates, false);
                let variable = self.variable(Kind::Float, 4);
                self.set(variable, value);
                variable
            }
            File::Input if !is_pixel => {
                let value = self.attribute(number);
                let variable = self.variable(Kind::Float, 4);
                self.set(variable, value);
                variable
            }
            _ => self.variable(Kind::Float, 4),
        };
        self.variables.insert((file, number), variable);
        variable
    }

    fn beyond(&mut self, operand: &Operand) -> Option<Value> {
        let (file, place) = operand.relative?;
        let variable = self.register(file, 0);
        let value = self.get(variable);
        Some(self.part(value, place.min(value.count - 1)))
    }

    fn selected(&mut self, file: File, number: u32, beyond: Value) -> Value {
        let known: Vec<(u32, Variable)> = self
            .variables
            .iter()
            .filter(|((of, at), _)| *of == file && *at >= number)
            .map(|((_, at), variable)| (*at, *variable))
            .collect();
        let mut value = self.number(0.0, 4);
        for (at, variable) in known {
            let index = self.emit.signed_number((at - number) as i32);
            let is_it = self
                .emit
                .compute(op::I_EQUAL, Kind::Bool, 1, &[beyond.id, index]);
            let one = self.get(variable);
            value = self.choose(is_it, one, value);
        }
        value
    }

    fn whole(&mut self, operand: &Operand) -> Result<Value> {
        let Operand { file, number, .. } = *operand;
        let beyond = self.beyond(operand);
        Ok(match (file, beyond) {
            (File::Constant, None) => match self.definitions.get(&(file, number)) {
                Some(row) => {
                    let row = *row;
                    self.emit.constants(Kind::Float, &row)
                }
                None => self.row(OWN, number, None),
            },
            (File::Constant, beyond) => self.row(OWN, number, beyond),
            (File::Integer, _) => {
                let row = self.integers(number);
                self.emit
                    .compute(op::CONVERT_S_TO_F, Kind::Float, 4, &[row.id])
            }
            (File::Miscellaneous, _) => {
                if number == 0 {
                    let place = self.pixel_place();
                    let across = self.parts(place, &[0, 1]);
                    let across = self.by(math::FLOOR, across);
                    let nothing = self.number(0.0, 2);
                    self.join(&[across, nothing])
                } else {
                    let side = self.side();
                    self.emit.spread(side, 4)
                }
            }
            (File::Loop, _) => {
                let variable = self.register(file, 0);
                let value = self.get(variable);
                let value = self
                    .emit
                    .compute(op::CONVERT_S_TO_F, Kind::Float, 1, &[value.id]);
                self.emit.spread(value, 4)
            }
            (File::Address, _) if !self.is_pixel() => {
                let variable = self.register(file, number);
                let value = self.get(variable);
                self.emit
                    .compute(op::CONVERT_S_TO_F, Kind::Float, 4, &[value.id])
            }
            (File::Sampler | File::Label | File::Condition | File::Predicate, _) => {
                return Err(unknown(format!("{file:?} as a number")));
            }
            (_, Some(beyond)) => self.selected(file, number, beyond),
            (_, None) => {
                let variable = self.register(file, number);
                let value = self.get(variable);
                self.emit.spread(value, 4)
            }
        })
    }

    pub(super) fn integers(&mut self, number: u32) -> Value {
        if let Some(row) = self.definitions.get(&(File::Integer, number)).copied() {
            return self.emit.constants(Kind::Signed, &row);
        }
        let row = self.row(STATE, environment::INTEGERS + number, None);
        self.emit.cast(row, Kind::Signed)
    }

    pub(super) fn condition(&mut self, operand: &Operand) -> Result<Value> {
        let holds = match operand.file {
            File::Condition => {
                let known = self.definitions.get(&(File::Condition, operand.number));
                if let Some(row) = known {
                    let holds = u64::from(row[0] != 0);
                    Value {
                        id: self.emit.wide_constant(Kind::Bool, holds),
                        kind: Kind::Bool,
                        count: 1,
                    }
                } else {
                    let row = self.state(environment::CONDITIONS);
                    let bits = self.part(row, 0);
                    let bits = self.emit.cast(bits, Kind::Unsigned);
                    let bit = self.emit.number(1 << operand.number);
                    let set =
                        self.emit
                            .compute(op::BITWISE_AND, Kind::Unsigned, 1, &[bits.id, bit]);
                    self.emit.is_nonzero(set)
                }
            }
            File::Predicate => {
                let variable = self.register(File::Predicate, 0);
                let all = self.get(variable);
                self.part(all, operand.swizzle[0].into())
            }
            file => return Err(unknown(format!("{file:?} as a condition"))),
        };
        Ok(if operand.modifier == modifier::NOT {
            self.emit
                .compute(op::LOGICAL_NOT, Kind::Bool, 1, &[holds.id])
        } else {
            holds
        })
    }

    pub(super) fn load(&mut self, operand: &Operand, places: &[usize]) -> Result<Value> {
        let whole = self.whole(operand)?;
        let from: Vec<usize> = places
            .iter()
            .map(|place| operand.swizzle[*place].into())
            .collect();
        let value = self.parts(whole, &from);
        Ok(self.modified(value, whole, operand.modifier))
    }

    pub(super) fn load_all(&mut self, operand: &Operand) -> Result<Value> {
        self.load(operand, &WHOLE)
    }

    pub(super) fn load_one(&mut self, operand: &Operand) -> Result<Value> {
        self.load(operand, &[3])
    }

    fn modified(&mut self, value: Value, whole: Value, how: u8) -> Value {
        use modifier as m;
        let count = value.count;
        let changed = match how {
            m::BIASED | m::BIASED_NEGATED => {
                let half = self.number(0.5, count);
                self.sub(value, half)
            }
            m::SIGNED | m::SIGNED_NEGATED => {
                let (two, one) = (self.number(2.0, count), self.number(1.0, count));
                let doubled = self.mul(value, two);
                self.sub(doubled, one)
            }
            m::COMPLEMENT => {
                let one = self.number(1.0, count);
                self.sub(one, value)
            }
            m::DOUBLED | m::DOUBLED_NEGATED => self.add(value, value),
            m::DIVIDED_BY_Z | m::DIVIDED_BY_W => {
                let divisor = self.part(whole, if how == m::DIVIDED_BY_Z { 2 } else { 3 });
                self.div(value, divisor)
            }
            m::ABSOLUTE | m::ABSOLUTE_NEGATED => self.by(math::F_ABS, value),
            _ => value,
        };
        match how {
            m::NEGATED
            | m::BIASED_NEGATED
            | m::SIGNED_NEGATED
            | m::DOUBLED_NEGATED
            | m::ABSOLUTE_NEGATED => self.negate(changed),
            _ => changed,
        }
    }

    pub(super) fn store(
        &mut self,
        to: &Operand,
        value: Value,
        predicate: Option<&Operand>,
    ) -> Result<()> {
        let mut value = self.emit.spread(value, 4);
        if value.kind == Kind::Float {
            if to.shift != 0 {
                let scale = self.number(2.0_f32.powi(to.shift), 4);
                value = self.mul(value, scale);
            }
            if to.saturates {
                value = self.saturate(value);
            }
        }
        let allowed = match predicate {
            Some(operand) => {
                let variable = self.register(File::Predicate, 0);
                let all = self.get(variable);
                let from: Vec<usize> = operand.swizzle.iter().map(|part| (*part).into()).collect();
                let picked = self.parts(all, &from);
                Some(if operand.modifier == modifier::NOT {
                    self.emit
                        .compute(op::LOGICAL_NOT, Kind::Bool, 4, &[picked.id])
                } else {
                    picked
                })
            }
            None => None,
        };
        if let Some(beyond) = self.beyond(to) {
            let known: Vec<(u32, Variable)> = self
                .variables
                .iter()
                .filter(|((of, at), _)| *of == to.file && *at >= to.number)
                .map(|((_, at), variable)| (*at, *variable))
                .collect();
            for (at, variable) in known {
                let index = self.emit.signed_number((at - to.number) as i32);
                let is_it = self
                    .emit
                    .compute(op::I_EQUAL, Kind::Bool, 1, &[beyond.id, index]);
                let is_it = self.emit.spread(is_it, 4);
                self.write(variable, value, to.mask, Some(is_it));
            }
            return Ok(());
        }
        let variable = self.register(to.file, to.number);
        self.write(variable, value, to.mask, allowed);
        Ok(())
    }

    fn write(&mut self, variable: Variable, value: Value, mask: u8, allowed: Option<Value>) {
        if variable.count == 1 {
            let first = self.part(value, mask.trailing_zeros().min(3) as usize);
            self.set(variable, first);
            return;
        }
        if mask == 0xf && allowed.is_none() {
            self.set(variable, value);
            return;
        }
        let before = self.get(variable);
        let mut value = value;
        if let Some(allowed) = allowed {
            value = self.choose(allowed, value, before);
        }
        let places: Vec<u32> = (0..4)
            .map(|place| {
                if mask >> place & 1 != 0 {
                    place + 4
                } else {
                    place
                }
            })
            .collect();
        let mut operands = vec![before.id, value.id];
        operands.extend(places);
        let mixed = self
            .emit
            .compute(op::VECTOR_SHUFFLE, value.kind, 4, &operands);
        self.set(variable, mixed);
    }
}
