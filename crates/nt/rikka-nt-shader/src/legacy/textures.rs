use super::arithmetic::source;
use super::decode::{File, Instruction, Operand, op as code};
use super::machine::{Machine, STATE};
use super::{Shape, environment, unknown};
use crate::emit::textures::{Extras, Texture, extra};
use crate::emit::values::{Kind, Value};
use crate::spirv::{Id, op, storage};
use crate::{Result, Slot};

#[derive(Clone, Copy, Debug)]
pub(super) struct Sampled {
    texture: Texture,
    image: Id,
    sampler: Id,
}

impl Sampled {
    pub(super) fn shape(&self) -> Shape {
        if self.texture.is_cube() {
            Shape::Cube
        } else if self.texture.coordinates() == 3 {
            Shape::Space
        } else {
            Shape::Plane
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Level {
    Implicit,
    Bias(Value),
    Exact(Value),
    Gradients(Value, Value),
}

impl Machine<'_> {
    pub(super) fn shapes(&mut self, shapes: &[Shape]) {
        self.shapes = shapes.to_vec();
    }

    pub(super) fn declare_sampler(&mut self, register: u32, word: u32) {
        const CUBE: u32 = 3;
        const SPACE: u32 = 4;
        let shape = match word >> 27 & 0xf {
            CUBE => Shape::Cube,
            SPACE => Shape::Space,
            _ => Shape::Plane,
        };
        self.declared.insert(register, shape);
    }

    fn sampled(&mut self, register: u32) -> Result<Sampled> {
        if let Some(known) = self.textures.get(&register) {
            return Ok(*known);
        }
        let bound = || self.shapes.get(register as usize).copied();
        let declared = self.declared.get(&register).copied();
        let dimension = match declared.or_else(bound).unwrap_or_default() {
            Shape::Plane => 3,
            Shape::Space => 5,
            Shape::Cube => 6,
        };
        let texture = self.emit.texture_kind(dimension, Kind::Float, None)?;
        let sampler_kind = self.emit.build.kind(op::TYPE_SAMPLER, &[]);
        let class = storage::UNIFORM_CONSTANT;
        let image = self.emit.build.global(texture.image, class);
        let sampler = self.emit.build.global(sampler_kind, class);
        let set = self.emit.stage.set();
        for (variable, slot) in [
            (image, Slot::Texture(register)),
            (sampler, Slot::Sampler(register)),
        ] {
            self.emit.decorate_binding(variable, set, slot.binding());
        }
        let sampled = Sampled {
            texture,
            image,
            sampler,
        };
        self.textures.insert(register, sampled);
        Ok(sampled)
    }

    pub(super) fn sample(
        &mut self,
        register: u32,
        coordinates: Value,
        level: Level,
    ) -> Result<Value> {
        let sampled = self.sampled(register)?;
        let texture = sampled.texture;
        let both = self
            .emit
            .build
            .kind(op::TYPE_SAMPLED_IMAGE, &[texture.image]);
        let sampler_kind = self.emit.build.kind(op::TYPE_SAMPLER, &[]);
        let image = self
            .emit
            .build
            .value(op::LOAD, texture.image, &[sampled.image]);
        let sampler = self
            .emit
            .build
            .value(op::LOAD, sampler_kind, &[sampled.sampler]);
        let pair = self
            .emit
            .build
            .value(op::SAMPLED_IMAGE, both, &[image, sampler]);
        let places: Vec<usize> = (0..texture.coordinates()).collect();
        let place = self.parts(coordinates, &places);
        let level = match level {
            Level::Implicit | Level::Bias(_) if !self.is_pixel() => {
                Level::Exact(self.number(0.0, 1))
            }
            level => level,
        };
        let mut extras = Extras::default();
        let is_implicit = match level {
            Level::Implicit => true,
            Level::Bias(bias) => {
                extras.add(extra::BIAS, &[bias.id]);
                true
            }
            Level::Exact(level) => {
                extras.add(extra::LEVEL, &[level.id]);
                false
            }
            Level::Gradients(x, y) => {
                let (x, y) = (self.parts(x, &places), self.parts(y, &places));
                extras.add(extra::GRADIENTS, &[x.id, y.id]);
                false
            }
        };
        let is_shadow = self.is_pixel()
            && self.pixel.shadows >> register & 1 != 0
            && !texture.is_cube()
            && texture.plain_coordinates() == 2;
        let mut operands = vec![pair, place.id];
        if is_shadow {
            let depth = self.part(coordinates, 2);
            let depth = self.saturate(depth);
            operands.push(depth.id);
            extras.append(&mut operands);
            let operation = if is_implicit {
                op::IMAGE_SAMPLE_DREF_IMPLICIT
            } else {
                op::IMAGE_SAMPLE_DREF_EXPLICIT
            };
            let lit = self.emit.compute(operation, Kind::Float, 1, &operands);
            return Ok(self.emit.spread(lit, 4));
        }
        extras.append(&mut operands);
        let operation = if is_implicit {
            op::IMAGE_SAMPLE_IMPLICIT
        } else {
            op::IMAGE_SAMPLE_EXPLICIT
        };
        Ok(self.emit.compute(operation, Kind::Float, 4, &operands))
    }

    pub(super) fn projected(&mut self, coordinates: Value) -> Value {
        let last = self.part(coordinates, 3);
        self.div(coordinates, last)
    }

    pub(super) fn texture(&mut self, instruction: &Instruction) -> Result<bool> {
        let Some(to) = &instruction.to else {
            return Ok(false);
        };
        let from = &instruction.from;
        let predicate = instruction.predicate.as_ref();
        let value = match instruction.op {
            code::TEX if self.version.0 >= 2 => {
                const PROJECTED: u8 = 1;
                const BIASED: u8 = 2;
                let coordinates = self.load_all(source(from, 0)?)?;
                let sampler = source(from, 1)?;
                let (coordinates, level) = match instruction.control {
                    PROJECTED => (self.projected(coordinates), Level::Implicit),
                    BIASED => {
                        let bias = self.part(coordinates, 3);
                        (coordinates, Level::Bias(bias))
                    }
                    _ => (coordinates, Level::Implicit),
                };
                self.sample_as(sampler, coordinates, level)?
            }
            code::TEX if self.version == (1, 4) => {
                let coordinates = self.load_all(source(from, 0)?)?;
                self.sample(to.number, coordinates, Level::Implicit)?
            }
            code::TEX => {
                let coordinates = self.coordinates(to.number);
                self.sample(to.number, coordinates, Level::Implicit)?
            }
            code::TEXLDL => {
                let coordinates = self.load_all(source(from, 0)?)?;
                let level = self.part(coordinates, 3);
                self.sample_as(source(from, 1)?, coordinates, Level::Exact(level))?
            }
            code::TEXLDD => {
                let coordinates = self.load_all(source(from, 0)?)?;
                let x = self.load_all(source(from, 2)?)?;
                let y = self.load_all(source(from, 3)?)?;
                self.sample_as(source(from, 1)?, coordinates, Level::Gradients(x, y))?
            }
            code::TEXCOORD if self.version == (1, 4) => self.load_all(source(from, 0)?)?,
            code::TEXCOORD => {
                let coordinates = self.coordinates(to.number);
                let bounded = self.saturate(coordinates);
                let color = self.parts(bounded, &[0, 1, 2]);
                self.padded(color)
            }
            code::TEXKILL => {
                self.kill(to)?;
                return Ok(true);
            }
            _ => return self.old_texture(instruction, to),
        };
        self.store(to, value, predicate)?;
        Ok(true)
    }

    fn sample_as(&mut self, sampler: &Operand, at: Value, level: Level) -> Result<Value> {
        let value = self.sample(sampler.number, at, level)?;
        let places: Vec<usize> = sampler.swizzle.iter().map(|part| (*part).into()).collect();
        Ok(self.parts(value, &places))
    }

    fn coordinates(&mut self, stage: u32) -> Value {
        let variable = self.register(File::Address, stage);
        let value = self.get(variable);
        if self.pixel.projected >> stage & 1 != 0 {
            self.projected(value)
        } else {
            value
        }
    }

    fn kill(&mut self, operand: &Operand) -> Result<()> {
        let places: Vec<usize> = if self.version.0 < 2 {
            vec![0, 1, 2]
        } else {
            (0..4)
                .filter(|place| operand.mask >> place & 1 != 0)
                .collect()
        };
        let plain = Operand {
            swizzle: [0, 1, 2, 3],
            modifier: 0,
            ..operand.clone()
        };
        let value = self.load(&plain, &places)?;
        let mut least = self.part(value, 0);
        for place in 1..value.count {
            let part = self.part(value, place);
            least = self.min(least, part);
        }
        let zero = self.number(0.0, 1);
        let is_below = self.compare(op::F_ORD_LESS_THAN, least, zero);
        self.drop_if(is_below);
        Ok(())
    }

    pub(super) fn bumped(&mut self, stage: u32, at: Value, by: Value) -> Value {
        let matrix = self.row(STATE, environment::BUMP_MATRICES + stage, None);
        let (u, v) = (self.part(by, 0), self.part(by, 1));
        let (first, second) = (self.parts(matrix, &[0, 1]), self.parts(matrix, &[2, 3]));
        let (first, second) = (self.mul(first, u), self.mul(second, v));
        let moved = self.add(first, second);
        let place = self.parts(at, &[0, 1]);
        self.add(place, moved)
    }

    pub(super) fn luminance(&mut self, stage: u32, bump: Value) -> Value {
        let row = self.row(STATE, environment::BUMP_LUMINANCE + stage, None);
        let (scale, offset) = (self.part(row, 0), self.part(row, 1));
        let brightness = self.part(bump, 2);
        let scaled = self.mul(brightness, scale);
        let sum = self.add(scaled, offset);
        self.saturate(sum)
    }

    fn value_of(&mut self, register: u32) -> Value {
        let variable = self.register(File::Address, register);
        self.get(variable)
    }

    fn matrix_row(&mut self, stage: u32, from: &Operand) -> Result<Value> {
        let coordinates = self.value_of(stage);
        let row = self.parts(coordinates, &[0, 1, 2]);
        let value = self.load(from, &[0, 1, 2])?;
        Ok(self.dot(row, value))
    }

    fn old_texture(&mut self, instruction: &Instruction, to: &Operand) -> Result<bool> {
        let from = &instruction.from;
        let stage = to.number;
        let zero = self.number(0.0, 1);
        let one = self.number(1.0, 1);
        let value = match instruction.op {
            code::TEXBEM | code::TEXBEML => {
                let bump = self.load_all(source(from, 0)?)?;
                let coordinates = self.coordinates(stage);
                let place = self.bumped(stage, coordinates, bump);
                let rest = self.parts(coordinates, &[2, 3]);
                let place = self.join(&[place, rest]);
                let color = self.sample(stage, place, Level::Implicit)?;
                if instruction.op == code::TEXBEML {
                    let brightness = self.luminance(stage, bump);
                    self.mul(color, brightness)
                } else {
                    color
                }
            }
            code::TEXREG2AR | code::TEXREG2GB | code::TEXREG2RGB => {
                let places = match instruction.op {
                    code::TEXREG2AR => [3, 0, 0],
                    code::TEXREG2GB => [1, 2, 0],
                    _ => [0, 1, 2],
                };
                let value = self.load(source(from, 0)?, &places)?;
                let place = self.padded(value);
                self.sample(stage, place, Level::Implicit)?
            }
            code::TEXM3X2PAD | code::TEXM3X3PAD => {
                let row = self.matrix_row(stage, source(from, 0)?)?;
                self.rows.push(row);
                return Ok(true);
            }
            code::TEXM3X2TEX => {
                let y = self.matrix_row(stage, source(from, 0)?)?;
                let x = self.rows.pop().unwrap_or(zero);
                let place = self.join(&[x, y, zero, one]);
                self.sample(stage, place, Level::Implicit)?
            }
            code::TEXM3X2DEPTH => {
                let w = self.matrix_row(stage, source(from, 0)?)?;
                let z = self.rows.pop().unwrap_or(zero);
                let depth = self.div(z, w);
                self.write_depth(depth);
                return Ok(true);
            }
            code::TEXM3X3 | code::TEXM3X3TEX => {
                let z = self.matrix_row(stage, source(from, 0)?)?;
                let y = self.rows.pop().unwrap_or(zero);
                let x = self.rows.pop().unwrap_or(zero);
                let place = self.join(&[x, y, z, one]);
                if instruction.op == code::TEXM3X3 {
                    place
                } else {
                    self.sample(stage, place, Level::Implicit)?
                }
            }
            code::TEXM3X3SPEC | code::TEXM3X3VSPEC => {
                let z = self.matrix_row(stage, source(from, 0)?)?;
                let y = self.rows.pop().unwrap_or(zero);
                let x = self.rows.pop().unwrap_or(zero);
                let normal = self.join(&[x, y, z]);
                let eye = if instruction.op == code::TEXM3X3SPEC {
                    self.load(source(from, 1)?, &[0, 1, 2])?
                } else {
                    let mut parts = Vec::new();
                    for stage in stage.saturating_sub(2)..=stage {
                        let coordinates = self.value_of(stage);
                        parts.push(self.part(coordinates, 3));
                    }
                    self.join(&parts)
                };
                let reflected = self.reflect(normal, eye);
                let place = self.padded(reflected);
                self.sample(stage, place, Level::Implicit)?
            }
            code::TEXDP3 | code::TEXDP3TEX => {
                let product = self.matrix_row(stage, source(from, 0)?)?;
                if instruction.op == code::TEXDP3 {
                    self.emit.spread(product, 4)
                } else {
                    let place = self.join(&[product, zero, zero, one]);
                    self.sample(stage, place, Level::Implicit)?
                }
            }
            code::TEXDEPTH => {
                let variable = self.register(to.file, stage);
                let value = self.get(variable);
                let (r, g) = (self.part(value, 0), self.part(value, 1));
                let depth = self.div(r, g);
                self.write_depth(depth);
                return Ok(true);
            }
            code::BEM => {
                let a = self.load_all(source(from, 0)?)?;
                let b = self.load_all(source(from, 1)?)?;
                let place = self.bumped(stage, a, b);
                self.join(&[place, zero, one])
            }
            other => return Err(unknown(format!("instruction {other}"))),
        };
        self.store(to, value, instruction.predicate.as_ref())?;
        Ok(true)
    }

    fn write_depth(&mut self, depth: Value) {
        let depth = self.saturate(depth);
        let depth = self.emit.spread(depth, 4);
        let variable = self.register(File::DepthOutput, 0);
        self.set(variable, depth);
    }

    fn reflect(&mut self, normal: Value, eye: Value) -> Value {
        let (along, square) = (self.dot(normal, eye), self.dot(normal, normal));
        let ratio = self.div(along, square);
        let twice = self.add(ratio, ratio);
        let part = self.mul(normal, twice);
        self.sub(part, eye)
    }
}
