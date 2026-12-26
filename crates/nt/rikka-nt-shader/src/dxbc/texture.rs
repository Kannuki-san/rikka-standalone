use super::Translator;
use super::declare::{Resource, View};
use super::decode::{Instruction, Operand, Register};
use super::opcode::Opcode;
use crate::emit::textures::{Extras, Texture, extra};
use crate::emit::values::{Kind, Value};
use crate::spirv::{Id, capability, math, op, storage};
use crate::{Error, Result};

fn plain(count: usize) -> Vec<usize> {
    (0..count).collect()
}

impl Translator<'_> {
    pub(super) fn resource_texture(&mut self, operand: &Operand) -> Result<(Id, Texture)> {
        let register = operand.number();
        let found = match operand.register {
            Register::UnorderedView => self.unordered.get(&register),
            _ => self.resources.get(&register),
        };
        let undeclared = || Error::Undeclared(format!("t{register}"));
        let resource = *found.ok_or_else(undeclared)?;
        let View::Texture(texture) = resource.view else {
            return Err(Error::UnsupportedOperand("memory as texture".into()));
        };
        let class = storage::UNIFORM_CONSTANT;
        let register = self.register_index(operand)?;
        let (pointer, _) = self.descriptor(resource.place, resource.block, class, register)?;
        Ok((pointer, texture))
    }

    pub(super) fn store_texel(
        &mut self,
        to: &Operand,
        resource: &Operand,
        texel: Value,
        saturates: bool,
    ) -> Result<()> {
        let from: Vec<usize> = to
            .places()
            .into_iter()
            .map(|place| usize::from(resource.swizzle[place]))
            .collect();
        let value = self.pick(texel, &from);
        self.store(to, value, saturates)
    }

    fn sampled_image(&mut self, resource: &Operand, sampler: &Operand) -> Result<(Id, Texture)> {
        let (variable, texture) = self.resource_texture(resource)?;
        let register = sampler.number();
        let place = *self
            .samplers
            .get(&register)
            .ok_or_else(|| Error::Undeclared(format!("s{register}")))?;
        let sampler_kind = self.build.kind(op::TYPE_SAMPLER, &[]);
        let both = self.build.kind(op::TYPE_SAMPLED_IMAGE, &[texture.image]);
        let image = self.load_descriptor(variable, texture.image);
        let class = storage::UNIFORM_CONSTANT;
        let register = self.register_index(sampler)?;
        let (sampler, _) = self.descriptor(place, sampler_kind, class, register)?;
        let sampler = self.load_descriptor(sampler, sampler_kind);
        let sampled = self.build.value(op::SAMPLED_IMAGE, both, &[image, sampler]);
        self.spread_non_uniform(image, sampled);
        self.spread_non_uniform(sampler, sampled);
        Ok((sampled, texture))
    }

    fn constant_offset(
        &mut self,
        instruction: &Instruction,
        texture: &Texture,
        extras: &mut Extras,
    ) {
        if instruction.offsets == [0; 3] || texture.is_cube() || texture.is_buffer() {
            return;
        }
        let bits: Vec<u32> = instruction.offsets[..texture.plain_coordinates()]
            .iter()
            .map(|offset| *offset as u32)
            .collect();
        let offset = self.constants(Kind::Signed, &bits);
        extras.add(extra::CONSTANT_OFFSET, &[offset.id]);
    }

    fn sample(&mut self, instruction: &Instruction) -> Result<()> {
        let operands = &instruction.operands;
        let (image, texture) = self.sampled_image(&operands[2], &operands[3])?;
        let at = self.load(&operands[1], &plain(texture.coordinates()), Kind::Float)?;
        let is_compared = matches!(instruction.opcode, Opcode::SampleC | Opcode::SampleCLz);
        let mut extras = Extras::default();
        let mut is_explicit = !self.is_pixel();
        match instruction.opcode {
            Opcode::SampleB => {
                let bias = self.load(&operands[4], &[0], Kind::Float)?;
                extras.add(extra::BIAS, &[bias.id]);
            }
            Opcode::SampleL => {
                let level = self.load(&operands[4], &[0], Kind::Float)?;
                extras.add(extra::LEVEL, &[level.id]);
                is_explicit = true;
            }
            Opcode::SampleD => {
                let places = plain(texture.plain_coordinates());
                let across = self.load(&operands[4], &places, Kind::Float)?;
                let down = self.load(&operands[5], &places, Kind::Float)?;
                extras.add(extra::GRADIENTS, &[across.id, down.id]);
                is_explicit = true;
            }
            _ if instruction.opcode == Opcode::SampleCLz || is_explicit => {
                let zero = self.real(0.0);
                extras.add(extra::LEVEL, &[zero]);
                is_explicit = true;
            }
            _ => {}
        }
        self.constant_offset(instruction, &texture, &mut extras);
        let mut sources = vec![image, at.id];
        if is_compared {
            sources.push(self.load(&operands[4], &[0], Kind::Float)?.id);
        }
        extras.append(&mut sources);
        let (operation, count) = match (is_compared, is_explicit) {
            (false, false) => (op::IMAGE_SAMPLE_IMPLICIT, 4),
            (false, true) => (op::IMAGE_SAMPLE_EXPLICIT, 4),
            (true, false) => (op::IMAGE_SAMPLE_DREF_IMPLICIT, 1),
            (true, true) => (op::IMAGE_SAMPLE_DREF_EXPLICIT, 1),
        };
        let texel = self.compute(operation, texture.kind, count, &sources);
        self.store_texel(&operands[0], &operands[2], texel, instruction.saturates())
    }

    fn fetch(&mut self, instruction: &Instruction) -> Result<()> {
        const LEVEL_PLACE: usize = 3;
        let operands = &instruction.operands;
        let (variable, texture) = self.resource_texture(&operands[2])?;
        let at = self.load(&operands[1], &plain(texture.coordinates()), Kind::Signed)?;
        let mut extras = Extras::default();
        if !texture.is_buffer() && !texture.is_multisampled {
            let level = self.load(&operands[1], &[LEVEL_PLACE], Kind::Signed)?;
            extras.add(extra::LEVEL, &[level.id]);
        }
        self.constant_offset(instruction, &texture, &mut extras);
        if texture.is_multisampled {
            let sample = self.load(&operands[3], &[0], Kind::Signed)?;
            extras.add(extra::SAMPLE, &[sample.id]);
        }
        let image = self.load_descriptor(variable, texture.image);
        let mut sources = vec![image, at.id];
        extras.append(&mut sources);
        let texel = self.compute(op::IMAGE_FETCH, texture.kind, 4, &sources);
        self.store_texel(&operands[0], &operands[2], texel, false)
    }

    fn gather(&mut self, instruction: &Instruction) -> Result<()> {
        let operands = &instruction.operands;
        let has_offset = matches!(instruction.opcode, Opcode::Gather4Po | Opcode::Gather4PoC);
        let is_compared = matches!(instruction.opcode, Opcode::Gather4C | Opcode::Gather4PoC);
        let first = 2 + usize::from(has_offset);
        let (resource, sampler) = (&operands[first], &operands[first + 1]);
        let (image, texture) = self.sampled_image(resource, sampler)?;
        let at = self.load(&operands[1], &plain(texture.coordinates()), Kind::Float)?;
        let mut extras = Extras::default();
        if has_offset {
            self.build.capability(capability::IMAGE_GATHER_EXTENDED);
            let offset = self.load(&operands[2], &[0, 1], Kind::Signed)?;
            extras.add(extra::OFFSET, &[offset.id]);
        } else {
            self.constant_offset(instruction, &texture, &mut extras);
        }
        let (operation, chosen) = if is_compared {
            let reference = self.load(&operands[first + 2], &[0], Kind::Float)?;
            (op::IMAGE_DREF_GATHER, reference.id)
        } else {
            let component = self.number(sampler.swizzle[0].into());
            (op::IMAGE_GATHER, component)
        };
        let mut sources = vec![image, at.id, chosen];
        extras.append(&mut sources);
        let texels = self.compute(operation, texture.kind, 4, &sources);
        self.store_texel(&operands[0], resource, texels, instruction.saturates())
    }

    fn measure(&mut self, instruction: &Instruction) -> Result<()> {
        const AS_FLOAT: u32 = 0;
        const AS_RECIPROCAL: u32 = 1;
        let operands = &instruction.operands;
        self.build.capability(capability::IMAGE_QUERY);
        let (variable, texture) = self.resource_texture(&operands[2])?;
        let image = self.load_descriptor(variable, texture.image);
        let is_unordered = operands[2].register == Register::UnorderedView;
        let len = texture.size_len();
        let has_levels = !is_unordered && !texture.is_multisampled && !texture.is_buffer();
        let (size, levels) = if has_levels {
            let level = self.load(&operands[1], &[0], Kind::Unsigned)?;
            (
                self.compute(
                    op::IMAGE_QUERY_SIZE_LOD,
                    Kind::Unsigned,
                    len,
                    &[image, level.id],
                ),
                self.compute(op::IMAGE_QUERY_LEVELS, Kind::Unsigned, 1, &[image]),
            )
        } else {
            (
                self.compute(op::IMAGE_QUERY_SIZE, Kind::Unsigned, len, &[image]),
                self.constant(Kind::Unsigned, 1, 1),
            )
        };
        let how = instruction.field(2);
        let plain_len = len - usize::from(texture.is_array);
        let mut parts = Vec::new();
        for place in 0..3 {
            let part = if place < len {
                self.pick(size, &[place])
            } else {
                self.constant(Kind::Unsigned, 1, 0)
            };
            parts.push(match how {
                AS_FLOAT | AS_RECIPROCAL => {
                    let part = self.compute(op::CONVERT_U_TO_F, Kind::Float, 1, &[part.id]);
                    if how == AS_RECIPROCAL && place < plain_len {
                        let one = self.real(1.0);
                        self.compute(op::F_DIV, Kind::Float, 1, &[one, part.id])
                    } else {
                        part
                    }
                }
                _ => part,
            });
        }
        parts.push(if matches!(how, AS_FLOAT | AS_RECIPROCAL) {
            self.compute(op::CONVERT_U_TO_F, Kind::Float, 1, &[levels.id])
        } else {
            levels
        });
        let all = self.join(&parts);
        self.store_texel(&operands[0], &operands[2], all, false)
    }

    fn measure_buffer(&mut self, instruction: &Instruction) -> Result<()> {
        let operands = &instruction.operands;
        let register = operands[1].number();
        let resource = match operands[1].register {
            Register::UnorderedView => self.unordered.get(&register),
            _ => self.resources.get(&register),
        }
        .copied()
        .ok_or_else(|| Error::Undeclared(format!("t{register}")))?;
        let count = match resource.view {
            View::Texture(texture) => {
                self.build.capability(capability::IMAGE_QUERY);
                let (pointer, _) = self.resource_texture(&operands[1])?;
                let image = self.load_descriptor(pointer, texture.image);
                self.compute(op::IMAGE_QUERY_SIZE, Kind::Unsigned, 1, &[image])
            }
            View::Words { stride } => {
                let Resource { place, block, .. } = resource;
                let register = self.register_index(&operands[1])?;
                let memory = self.view_memory(place, block, stride, register)?;
                let words = match memory.len {
                    Some(id) => Value {
                        id,
                        kind: Kind::Unsigned,
                        count: 1,
                    },
                    None if memory.class == storage::PHYSICAL => {
                        self.constant(Kind::Unsigned, 1, 0)
                    }
                    None => self.compute(op::ARRAY_LENGTH, Kind::Unsigned, 1, &[memory.pointer, 0]),
                };
                match stride {
                    Some(stride) => {
                        let stride = self.number((stride / 4).max(1));
                        self.compute(op::U_DIV, Kind::Unsigned, 1, &[words.id, stride])
                    }
                    None => {
                        let len = self.number(4);
                        self.compute(op::I_MUL, Kind::Unsigned, 1, &[words.id, len])
                    }
                }
            }
        };
        self.store(&operands[0], count, false)
    }

    fn interpolate_again(&mut self, instruction: &Instruction) -> Result<()> {
        let operands = &instruction.operands;
        self.build.capability(capability::INTERPOLATION_FUNCTION);
        let register = operands[1].number();
        let variable = self
            .input_variable(register)
            .ok_or_else(|| Error::Undeclared(format!("v{register}")))?;
        let value = match instruction.opcode {
            Opcode::EvalCentroid => {
                self.mathematics(math::INTERPOLATE_CENTROID, Kind::Float, 4, &[variable])
            }
            Opcode::EvalSampleIndex => {
                let sample = self.load(&operands[2], &[0], Kind::Unsigned)?;
                self.mathematics(
                    math::INTERPOLATE_SAMPLE,
                    Kind::Float,
                    4,
                    &[variable, sample.id],
                )
            }
            _ => {
                const STEPS: f32 = 16.0;
                let offset = self.load(&operands[2], &[0, 1], Kind::Signed)?;
                let offset = self.compute(op::CONVERT_S_TO_F, Kind::Float, 2, &[offset.id]);
                let steps = self.constant(Kind::Float, 2, STEPS.to_bits());
                let offset = self.compute(op::F_DIV, Kind::Float, 2, &[offset.id, steps.id]);
                self.mathematics(
                    math::INTERPOLATE_OFFSET,
                    Kind::Float,
                    4,
                    &[variable, offset.id],
                )
            }
        };
        self.store_texel(&operands[0], &operands[1], value, instruction.saturates())
    }

    pub(super) fn texture(&mut self, instruction: &Instruction) -> Result<bool> {
        let operands = &instruction.operands;
        match instruction.opcode {
            Opcode::Sample
            | Opcode::SampleB
            | Opcode::SampleL
            | Opcode::SampleD
            | Opcode::SampleC
            | Opcode::SampleCLz => self.sample(instruction)?,
            Opcode::Ld | Opcode::LdMs => self.fetch(instruction)?,
            Opcode::Gather4 | Opcode::Gather4C | Opcode::Gather4Po | Opcode::Gather4PoC => {
                self.gather(instruction)?;
            }
            Opcode::Resinfo => self.measure(instruction)?,
            Opcode::Bufinfo => self.measure_buffer(instruction)?,
            Opcode::Lod => {
                self.build.capability(capability::IMAGE_QUERY);
                let (image, texture) = self.sampled_image(&operands[2], &operands[3])?;
                let at = self.load(
                    &operands[1],
                    &plain(texture.plain_coordinates()),
                    Kind::Float,
                )?;
                let levels = self.compute(op::IMAGE_QUERY_LOD, Kind::Float, 2, &[image, at.id]);
                let none = self.constant(Kind::Float, 2, 0);
                let all = self.join(&[levels, none]);
                self.store_texel(&operands[0], &operands[2], all, false)?;
            }
            Opcode::SampleInfo => {
                let samples = if operands[1].register == Register::Resource {
                    self.build.capability(capability::IMAGE_QUERY);
                    let (variable, texture) = self.resource_texture(&operands[1])?;
                    let image = self.load_descriptor(variable, texture.image);
                    self.compute(op::IMAGE_QUERY_SAMPLES, Kind::Unsigned, 1, &[image])
                } else {
                    self.constant(Kind::Unsigned, 1, 1)
                };
                let samples = if instruction.field(1) == 0 {
                    self.compute(op::CONVERT_U_TO_F, Kind::Float, 1, &[samples.id])
                } else {
                    samples
                };
                self.store(&operands[0], samples, false)?;
            }
            Opcode::SamplePos => self.sample_position(instruction)?,
            Opcode::EvalCentroid | Opcode::EvalSampleIndex | Opcode::EvalSnapped => {
                self.interpolate_again(instruction)?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn sample_position(&mut self, instruction: &Instruction) -> Result<()> {
        let operands = &instruction.operands;
        let count = if operands[1].register == Register::Resource {
            self.build.capability(capability::IMAGE_QUERY);
            let (variable, texture) = self.resource_texture(&operands[1])?;
            let image = self.load_descriptor(variable, texture.image);
            self.compute(op::IMAGE_QUERY_SAMPLES, Kind::Unsigned, 1, &[image])
        } else {
            self.constant(Kind::Unsigned, 1, 1)
        };
        let sample = self.load(&operands[2], &[0], Kind::Unsigned)?;
        let place = self.sample_place(count, sample);
        let none = self.constant(Kind::Float, 2, 0);
        let all = self.join(&[place, none]);
        self.store_texel(&operands[0], &operands[1], all, false)
    }
}
