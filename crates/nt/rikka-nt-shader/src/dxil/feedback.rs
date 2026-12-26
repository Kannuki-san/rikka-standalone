use super::Lowering;
use super::module::ValueId;
use super::resources::Handle;
use crate::emit::values::{Kind, Value};
use crate::spirv::{Id, capability, math, op, storage};
use crate::{Error, Result};

const OF_FINEST_LEVEL: u32 = 0;
const SCOPE_DEVICE: u32 = 1;
const NO_ORDER: u32 = 0;
const AXES: usize = 2;

struct Map {
    pointer: Id,
    region_bits: Value,
    layer: Option<Id>,
}

#[derive(Clone, Copy)]
struct Sampled {
    place: Value,
    size: Value,
}

impl Lowering<'_> {
    pub(super) fn write_feedback(&mut self, number: u32, arguments: &[ValueId]) -> Result<()> {
        const PLACE: usize = 4;
        let handle = self.handle(arguments[1])?;
        let (sampled, texture) = self.sampled(arguments[2], arguments[3])?;
        let place = self.vector(&arguments[PLACE..PLACE + AXES])?;
        self.needs(&[capability::IMAGE_QUERY]);
        let image = self.build.value(op::IMAGE, texture.image, &[sampled]);
        let zero = self.number(0);
        let size = self.compute(
            op::IMAGE_QUERY_SIZE_LOD,
            Kind::Unsigned,
            texture.size_len(),
            &[image, zero],
        );
        let size = self.pick(size, &[0, 1]);
        let levels = self.compute(op::IMAGE_QUERY_LEVELS, Kind::Unsigned, 1, &[image]);
        let level = self.needed_level(number, arguments, (sampled, place), size)?;
        let layer = if texture.is_array {
            let layer = self.value(arguments[PLACE + AXES])?;
            let whole = self.mathematics(math::ROUND_EVEN, Kind::Float, 1, &[layer]);
            let least = self.real(0.0);
            let whole = self.mathematics(math::N_MAX, Kind::Float, 1, &[whole.id, least]);
            Some(
                self.compute(op::CONVERT_F_TO_U, Kind::Unsigned, 1, &[whole.id])
                    .id,
            )
        } else {
            None
        };
        let map = self.feedback_map(&handle, layer)?;
        let sampled = Sampled {
            place: self.within(place),
            size,
        };
        self.note_levels(&map, sampled, level, levels, handle.contents.component);
        Ok(())
    }

    fn needed_level(
        &mut self,
        number: u32,
        arguments: &[ValueId],
        (sampled, place): (Id, Value),
        size: Value,
    ) -> Result<Value> {
        const BIASED: u32 = 175;
        const AT_LEVEL: u32 = 176;
        const WITH_GRADIENTS: u32 = 177;
        const FIRST: usize = 8;
        let (level, clamp) = match number {
            AT_LEVEL => (self.typed(arguments[FIRST])?, None),
            WITH_GRADIENTS => {
                let level = self.level_of_gradients(&arguments[FIRST..FIRST + 6], size)?;
                (level, arguments.get(FIRST + 6))
            }
            _ => {
                let both = self.compute(op::IMAGE_QUERY_LOD, Kind::Float, 2, &[sampled, place.id]);
                let level = self.pick(both, &[1]);
                if number == BIASED {
                    let bias = self.value(arguments[FIRST])?;
                    let level = self.compute(op::F_ADD, Kind::Float, 1, &[level.id, bias]);
                    (level, arguments.get(FIRST + 1))
                } else {
                    (level, arguments.get(FIRST))
                }
            }
        };
        Ok(match clamp {
            Some(clamp) if !self.is_undefined(*clamp) => {
                let clamp = self.value(*clamp)?;
                self.mathematics(math::N_MAX, Kind::Float, 1, &[level.id, clamp])
            }
            _ => level,
        })
    }

    fn level_of_gradients(&mut self, gradients: &[ValueId], size: Value) -> Result<Value> {
        const DOWN: usize = 3;
        let size = self.compute(op::CONVERT_U_TO_F, Kind::Float, AXES, &[size.id]);
        let mut squares = Vec::new();
        for first in [0, DOWN] {
            let gradient = self.vector(&gradients[first..first + AXES])?;
            let texels = self.compute(op::F_MUL, Kind::Float, AXES, &[gradient.id, size.id]);
            let square = self.compute(op::DOT, Kind::Float, 1, &[texels.id, texels.id]);
            squares.push(square.id);
        }
        let most = self.mathematics(math::N_MAX, Kind::Float, 1, &squares);
        let level = self.mathematics(math::LOG2, Kind::Float, 1, &[most.id]);
        let half = self.real(0.5);
        Ok(self.compute(op::F_MUL, Kind::Float, 1, &[level.id, half]))
    }

    fn within(&mut self, place: Value) -> Value {
        let (zero, one) = (
            self.constant(Kind::Float, AXES, 0),
            self.constant(Kind::Float, AXES, 1f32.to_bits()),
        );
        let repeated = self.mathematics(math::FRACT, Kind::Float, AXES, &[place.id]);
        let limited = self.mathematics(
            math::N_CLAMP,
            Kind::Float,
            AXES,
            &[place.id, zero.id, one.id],
        );
        let is_inside = self.compute(op::F_ORD_EQUAL, Kind::Bool, AXES, &[place.id, limited.id]);
        let operands = [is_inside.id, place.id, repeated.id];
        self.compute(op::SELECT, Kind::Float, AXES, &operands)
    }

    fn feedback_map(&mut self, handle: &Handle, layer: Option<Id>) -> Result<Map> {
        const R32_UNSIGNED: u32 = 33;
        let dimension = handle.contents.dimension();
        let texture = self.texture_kind(dimension, Kind::Unsigned, Some(R32_UNSIGNED))?;
        let (pointer, index) =
            self.bound_descriptor(handle, texture.image, storage::UNIFORM_CONSTANT)?;
        let index = index.ok_or_else(|| Error::UnsupportedOperand("feedback map".to_owned()))?;
        let bits = self.region_note(index);
        Ok(Map {
            pointer,
            region_bits: bits,
            layer: layer.filter(|_| texture.is_array),
        })
    }

    fn note_levels(
        &mut self,
        map: &Map,
        sampled: Sampled,
        level: Value,
        levels: Value,
        purpose: u32,
    ) {
        let one = self.number(1);
        let last = self.compute(op::I_SUB, Kind::Unsigned, 1, &[levels.id, one]);
        let last_real = self.compute(op::CONVERT_U_TO_F, Kind::Float, 1, &[last.id]);
        let zero = self.real(0.0);
        let operands = [level.id, zero, last_real.id];
        let level = self.mathematics(math::N_CLAMP, Kind::Float, 1, &operands);
        let finer = self.mathematics(math::FLOOR, Kind::Float, 1, &[level.id]);
        let finer = self.compute(op::CONVERT_F_TO_U, Kind::Unsigned, 1, &[finer.id]);
        if purpose == OF_FINEST_LEVEL {
            self.note_level(map, sampled, finer, true);
            return;
        }
        self.note_level(map, sampled, finer, false);
        let coarser = self.mathematics(math::CEIL, Kind::Float, 1, &[level.id]);
        let coarser = self.compute(op::CONVERT_F_TO_U, Kind::Unsigned, 1, &[coarser.id]);
        self.note_level(map, sampled, coarser, false);
    }

    fn note_level(&mut self, map: &Map, sampled: Sampled, level: Value, is_of_whole: bool) {
        let ones = self.constant(Kind::Unsigned, AXES, 1);
        let levels = self.spread(level, AXES);
        let operands = [sampled.size.id, levels.id];
        let size = self.compute(op::SHIFT_RIGHT_LOGICAL, Kind::Unsigned, AXES, &operands);
        let size = self.mathematics(math::U_MAX, Kind::Unsigned, AXES, &[size.id, ones.id]);
        let size_real = self.compute(op::CONVERT_U_TO_F, Kind::Float, AXES, &[size.id]);
        let center = self.compute(
            op::F_MUL,
            Kind::Float,
            AXES,
            &[sampled.place.id, size_real.id],
        );
        let last = self.compute(op::I_SUB, Kind::Unsigned, AXES, &[size.id, ones.id]);
        let last = self.compute(op::CONVERT_U_TO_F, Kind::Float, AXES, &[last.id]);
        let zero = self.constant(Kind::Float, AXES, 0);
        let one = self.number(1);
        let bit = self.compute(op::SHIFT_LEFT_LOGICAL, Kind::Unsigned, 1, &[one, level.id]);
        for corner in [[-0.5f32, -0.5], [0.5, -0.5], [-0.5, 0.5], [0.5, 0.5]] {
            let beyond = self.constants(Kind::Float, &corner.map(f32::to_bits));
            let at = self.compute(op::F_ADD, Kind::Float, AXES, &[center.id, beyond.id]);
            let at = self.mathematics(math::FLOOR, Kind::Float, AXES, &[at.id]);
            let at = self.mathematics(math::N_CLAMP, Kind::Float, AXES, &[at.id, zero.id, last.id]);
            let mut texel = self.compute(op::CONVERT_F_TO_U, Kind::Unsigned, AXES, &[at.id]);
            if is_of_whole {
                let operands = [texel.id, levels.id];
                texel = self.compute(op::SHIFT_LEFT_LOGICAL, Kind::Unsigned, AXES, &operands);
            }
            let operands = [texel.id, map.region_bits.id];
            let region = self.compute(op::SHIFT_RIGHT_LOGICAL, Kind::Unsigned, AXES, &operands);
            self.note_region(map, region, bit.id);
        }
    }

    fn note_region(&mut self, map: &Map, region: Value, bit: Id) {
        let place = match map.layer {
            Some(layer) => {
                let layer = Value {
                    id: layer,
                    kind: Kind::Unsigned,
                    count: 1,
                };
                self.join(&[region, layer])
            }
            None => region,
        };
        let whole = self.unsigned(1);
        let kind = self.build.kind(op::TYPE_POINTER, &[storage::IMAGE, whole]);
        let sample = self.number(0);
        let operands = [map.pointer, place.id, sample];
        let texel = self.build.value(op::IMAGE_TEXEL_POINTER, kind, &operands);
        self.spread_non_uniform(map.pointer, texel);
        let (scope, order) = (self.number(SCOPE_DEVICE), self.number(NO_ORDER));
        let operands = [texel, scope, order, bit];
        self.compute(op::ATOMIC_OR, Kind::Unsigned, 1, &operands);
    }
}
