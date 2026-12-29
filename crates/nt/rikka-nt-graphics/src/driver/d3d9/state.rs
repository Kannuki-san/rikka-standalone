use rikka_nt_shader::legacy::{Fog, SAMPLERS};
use rikka_vulkan::vk;

use super::formats::number;
use crate::driver::state::{
    BlendRequest, DepthRequest, RasterRequest, StencilSide, TARGETS as ALL_TARGETS, TargetBlend,
};
use crate::gpu::{Format, SamplerKey};

pub(super) mod render {
    pub(crate) const DEPTH_TEST: usize = 7;
    pub(crate) const FILL: usize = 8;
    pub(crate) const SHADE: usize = 9;
    pub(crate) const DEPTH_WRITE: usize = 14;
    pub(crate) const ALPHA_TEST: usize = 15;
    pub(crate) const SOURCE_BLEND: usize = 19;
    pub(crate) const TARGET_BLEND: usize = 20;
    pub(crate) const CULL: usize = 22;
    pub(crate) const DEPTH_COMPARE: usize = 23;
    pub(crate) const ALPHA_REFERENCE: usize = 24;
    pub(crate) const ALPHA_COMPARE: usize = 25;
    pub(crate) const BLENDS: usize = 27;
    pub(crate) const FOG: usize = 28;
    pub(crate) const FOG_COLOR: usize = 34;
    pub(crate) const PIXEL_FOG: usize = 35;
    pub(crate) const FOG_START: usize = 36;
    pub(crate) const FOG_END: usize = 37;
    pub(crate) const FOG_DENSITY: usize = 38;
    pub(crate) const STENCIL_TEST: usize = 52;
    pub(crate) const STENCIL_FAIL: usize = 53;
    pub(crate) const STENCIL_DEPTH_FAIL: usize = 54;
    pub(crate) const STENCIL_PASS: usize = 55;
    pub(crate) const STENCIL_COMPARE: usize = 56;
    pub(crate) const STENCIL_REFERENCE: usize = 57;
    pub(crate) const STENCIL_READ_MASK: usize = 58;
    pub(crate) const STENCIL_WRITE_MASK: usize = 59;
    pub(crate) const CLIP_PLANES: usize = 152;
    pub(crate) const POINT_SIZE: usize = 154;
    pub(crate) const LEAST_POINT_SIZE: usize = 155;
    pub(crate) const POINT_SPRITES: usize = 156;
    pub(crate) const SAMPLES: usize = 161;
    pub(crate) const SAMPLE_MASK: usize = 162;
    pub(crate) const GREATEST_POINT_SIZE: usize = 166;
    pub(crate) const COLOR_WRITE: usize = 168;
    pub(crate) const BLEND_OPERATION: usize = 171;
    pub(crate) const SCISSORS: usize = 174;
    pub(crate) const SLOPE_BIAS: usize = 175;
    pub(crate) const ABILITY: usize = 181;
    pub(crate) const TWO_SIDED_STENCIL: usize = 185;
    pub(crate) const BACK_STENCIL: usize = 186;
    pub(crate) const COLOR_WRITE_1: usize = 190;
    pub(crate) const BLEND_FACTOR: usize = 193;
    pub(crate) const SRGB_WRITE: usize = 194;
    pub(crate) const DEPTH_BIAS: usize = 195;
    pub(crate) const SEPARATE_ALPHA: usize = 206;
    pub(crate) const SOURCE_BLEND_ALPHA: usize = 207;
    pub(crate) const TARGET_BLEND_ALPHA: usize = 208;
    pub(crate) const BLEND_OPERATION_ALPHA: usize = 209;
    pub(crate) const COUNT: usize = 256;
}

pub(super) mod stage {
    pub(crate) const BUMP_MATRIX: usize = 7;
    pub(crate) const ADDRESS_U: usize = 13;
    pub(crate) const ADDRESS_V: usize = 14;
    pub(crate) const BORDER: usize = 15;
    pub(crate) const NEAR_FILTER: usize = 16;
    pub(crate) const FAR_FILTER: usize = 17;
    pub(crate) const LEVEL_FILTER: usize = 18;
    pub(crate) const LEVEL_BIAS: usize = 19;
    pub(crate) const FIRST_LEVEL: usize = 20;
    pub(crate) const ANISOTROPY: usize = 21;
    pub(crate) const BUMP_SCALE: usize = 22;
    pub(crate) const BUMP_OFFSET: usize = 23;
    pub(crate) const TRANSFORM: usize = 24;
    pub(crate) const ADDRESS_W: usize = 25;
    pub(crate) const SRGB: usize = 29;
    pub(crate) const COUNT: usize = 36;
}

pub(super) const SLOTS: usize = FIRST_VERTEX_SLOT + 4;
pub(super) const FIRST_VERTEX_SLOT: usize = SAMPLERS + 1;
pub(super) const TARGETS: usize = 4;

pub(super) fn slot_of(asked: u32) -> Option<usize> {
    const DISPLACEMENT: u32 = 256;
    let slot = match asked {
        0..DISPLACEMENT => asked as usize,
        _ => (asked - DISPLACEMENT) as usize + SAMPLERS,
    };
    (slot < SLOTS).then_some(slot)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Changes(u32);

impl Changes {
    pub(super) const NONE: Self = Self(0);
    pub(super) const TARGETS: Self = Self(1 << 0);
    pub(super) const VIEWPORT: Self = Self(1 << 1);
    pub(super) const BLEND: Self = Self(1 << 2);
    pub(super) const DEPTH: Self = Self(1 << 3);
    pub(super) const RASTER: Self = Self(1 << 4);
    pub(super) const INPUT: Self = Self(1 << 5);
    pub(super) const STREAMS: Self = Self(1 << 6);
    pub(super) const INDICES: Self = Self(1 << 7);
    pub(super) const VERTEX_PROGRAM: Self = Self(1 << 8);
    pub(super) const PIXEL_PROGRAM: Self = Self(1 << 9);
    pub(super) const VERTEX_CONSTANTS: Self = Self(1 << 10);
    pub(super) const PIXEL_CONSTANTS: Self = Self(1 << 11);
    pub(super) const VERTEX_ENVIRONMENT: Self = Self(1 << 12);
    pub(super) const PIXEL_ENVIRONMENT: Self = Self(1 << 13);
    pub(super) const PLACEMENT: Self = Self(1 << 14);
    pub(super) const TEXTURES: Self = Self(1 << 15);
    pub(super) const PROGRAMS: Self = Self(Self::VERTEX_PROGRAM.0 | Self::PIXEL_PROGRAM.0);
    pub(super) const ENVIRONMENTS: Self =
        Self(Self::VERTEX_ENVIRONMENT.0 | Self::PIXEL_ENVIRONMENT.0);
    pub(super) const CONSTANTS: Self = Self(
        Self::VERTEX_CONSTANTS.0
            | Self::PIXEL_CONSTANTS.0
            | Self::ENVIRONMENTS.0
            | Self::PLACEMENT.0,
    );
    pub(super) const ALL: Self = Self(0xffff);

    pub(super) const fn and(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub(super) const fn has(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    pub(super) fn add(&mut self, other: Self) {
        self.0 |= other.0;
    }

    pub(super) fn take(&mut self, other: Self) -> bool {
        let had = self.has(other);
        self.0 &= !other.0;
        had
    }
}

pub(super) fn affected(state: usize) -> Changes {
    use Changes as C;
    use render as r;
    match state {
        r::DEPTH_TEST
        | r::DEPTH_WRITE
        | r::DEPTH_COMPARE
        | r::STENCIL_TEST..=r::STENCIL_WRITE_MASK
        | r::TWO_SIDED_STENCIL..=189 => C::DEPTH,
        r::FILL | r::CULL | r::SLOPE_BIAS | r::DEPTH_BIAS | r::SAMPLES | r::SAMPLE_MASK => {
            C::RASTER
        }
        r::SCISSORS => C::RASTER.and(C::VIEWPORT),
        r::SOURCE_BLEND
        | r::TARGET_BLEND
        | r::BLENDS
        | r::COLOR_WRITE
        | r::BLEND_OPERATION
        | r::ABILITY
        | r::COLOR_WRITE_1..=r::BLEND_FACTOR
        | r::SEPARATE_ALPHA..=r::BLEND_OPERATION_ALPHA => C::BLEND,
        r::SHADE | r::ALPHA_TEST | r::ALPHA_COMPARE | r::POINT_SPRITES => C::PIXEL_PROGRAM,
        r::FOG | r::PIXEL_FOG => C::PIXEL_PROGRAM,
        r::ALPHA_REFERENCE | r::FOG_COLOR | r::FOG_START..=r::FOG_DENSITY => C::PIXEL_ENVIRONMENT,
        r::CLIP_PLANES => C::VERTEX_PROGRAM.and(C::VERTEX_ENVIRONMENT),
        r::POINT_SIZE | r::LEAST_POINT_SIZE | r::GREATEST_POINT_SIZE => C::VERTEX_ENVIRONMENT,
        r::SRGB_WRITE => C::TARGETS,
        _ => C::NONE,
    }
}

pub(super) fn affected_by_stage(state: usize) -> Changes {
    use Changes as C;
    use stage as s;
    match state {
        s::TRANSFORM => C::PROGRAMS,
        s::BUMP_MATRIX..=10 | s::BUMP_SCALE | s::BUMP_OFFSET => C::PIXEL_ENVIRONMENT,
        _ => C::TEXTURES,
    }
}

pub(super) fn color_of(color: u32) -> [f32; 4] {
    let [blue, green, red, alpha] = color.to_le_bytes();
    [red, green, blue, alpha].map(|part| f32::from(part) / 255.0)
}

#[derive(Debug)]
pub(super) struct State {
    pub(super) render: [u32; render::COUNT],
    pub(super) stages: [[u32; stage::COUNT]; SLOTS],
}

impl Default for State {
    fn default() -> Self {
        use render as r;
        const ONE: u32 = 1f32.to_bits();
        const ALWAYS: u32 = 8;
        const LESS_OR_EQUAL: u32 = 4;
        let mut render = [0; r::COUNT];
        for (state, value) in [
            (r::DEPTH_TEST, 1),
            (r::FILL, 3),
            (r::SHADE, 2),
            (r::DEPTH_WRITE, 1),
            (r::SOURCE_BLEND, 2),
            (r::TARGET_BLEND, 1),
            (r::CULL, 3),
            (r::DEPTH_COMPARE, LESS_OR_EQUAL),
            (r::ALPHA_COMPARE, ALWAYS),
            (r::FOG_END, ONE),
            (r::FOG_DENSITY, ONE),
            (r::STENCIL_FAIL, 1),
            (r::STENCIL_DEPTH_FAIL, 1),
            (r::STENCIL_PASS, 1),
            (r::STENCIL_COMPARE, ALWAYS),
            (r::STENCIL_READ_MASK, u32::MAX),
            (r::STENCIL_WRITE_MASK, u32::MAX),
            (r::POINT_SIZE, ONE),
            (r::LEAST_POINT_SIZE, ONE),
            (r::SAMPLES, 1),
            (r::SAMPLE_MASK, u32::MAX),
            (r::GREATEST_POINT_SIZE, 64f32.to_bits()),
            (r::COLOR_WRITE, 0xf),
            (r::BLEND_OPERATION, 1),
            (r::BACK_STENCIL, 1),
            (r::BACK_STENCIL + 1, 1),
            (r::BACK_STENCIL + 2, 1),
            (r::BACK_STENCIL + 3, ALWAYS),
            (r::COLOR_WRITE_1, 0xf),
            (r::COLOR_WRITE_1 + 1, 0xf),
            (r::COLOR_WRITE_1 + 2, 0xf),
            (r::BLEND_FACTOR, u32::MAX),
            (r::SOURCE_BLEND_ALPHA, 2),
            (r::TARGET_BLEND_ALPHA, 1),
            (r::BLEND_OPERATION_ALPHA, 1),
        ] {
            render[state] = value;
        }
        let stages = std::array::from_fn(|_| {
            let mut states = [0; stage::COUNT];
            for (state, value) in [
                (stage::ADDRESS_U, 1),
                (stage::ADDRESS_V, 1),
                (stage::ADDRESS_W, 1),
                (stage::NEAR_FILTER, 1),
                (stage::FAR_FILTER, 1),
                (stage::ANISOTROPY, 1),
            ] {
                states[state] = value;
            }
            states
        });
        Self { render, stages }
    }
}

impl State {
    pub(super) fn is_on(&self, state: usize) -> bool {
        self.render[state] != 0
    }

    pub(super) fn real(&self, state: usize) -> f32 {
        f32::from_bits(self.render[state])
    }

    pub(super) fn fog(&self) -> Fog {
        if !self.is_on(render::FOG) {
            return Fog::None;
        }
        match self.render[render::PIXEL_FOG] {
            1 => Fog::Exponential,
            2 => Fog::Squared,
            3 => Fog::Linear,
            _ => Fog::Vertex,
        }
    }

    pub(super) fn is_projected(&self, stage: usize) -> bool {
        const PROJECTED: u32 = 0x100;
        self.stages[stage][stage::TRANSFORM] & PROJECTED != 0
    }

    pub(super) fn covers_by_alpha(&self) -> bool {
        self.render[render::ABILITY] == number::ALPHA_TO_COVERAGE
    }

    pub(super) fn blend(&self, has_alpha: bool) -> BlendRequest {
        const BOTH_SOURCE_ALPHA: u32 = 12;
        const BOTH_INVERSE_SOURCE_ALPHA: u32 = 13;
        const SOURCE_ALPHA: u32 = 5;
        const INVERSE_SOURCE_ALPHA: u32 = 6;
        let get = |state: usize| self.render[state];
        let factors = |source: u32, target: u32| match source {
            BOTH_SOURCE_ALPHA => (SOURCE_ALPHA, INVERSE_SOURCE_ALPHA),
            BOTH_INVERSE_SOURCE_ALPHA => (INVERSE_SOURCE_ALPHA, SOURCE_ALPHA),
            _ => (source, target),
        };
        let known = |factor: u32| {
            const ZERO: u32 = 1;
            const ONE: u32 = 2;
            const TARGET_ALPHA: u32 = 7;
            const INVERSE_TARGET_ALPHA: u32 = 8;
            const ALPHA_SATURATED: u32 = 11;
            match factor {
                TARGET_ALPHA if !has_alpha => ONE,
                INVERSE_TARGET_ALPHA | ALPHA_SATURATED if !has_alpha => ZERO,
                factor => factor,
            }
        };
        let color = factors(get(render::SOURCE_BLEND), get(render::TARGET_BLEND));
        let operation = get(render::BLEND_OPERATION);
        let (alpha, operation_alpha) = if self.is_on(render::SEPARATE_ALPHA) {
            let factors = factors(
                get(render::SOURCE_BLEND_ALPHA),
                get(render::TARGET_BLEND_ALPHA),
            );
            (factors, get(render::BLEND_OPERATION_ALPHA))
        } else {
            (color, operation)
        };
        let target = |index: usize| TargetBlend {
            is_enabled: u32::from(self.is_on(render::BLENDS)),
            has_logic: 0,
            source: known(color.0),
            destination: known(color.1),
            operation,
            source_alpha: known(alpha.0),
            destination_alpha: known(alpha.1),
            operation_alpha,
            logic: 0,
            mask: match index {
                0 => get(render::COLOR_WRITE),
                1..TARGETS => get(render::COLOR_WRITE_1 + index - 1),
                _ => 0,
            },
        };
        BlendRequest {
            covers_by_alpha: self.covers_by_alpha().into(),
            is_independent: 1,
            targets: std::array::from_fn::<_, ALL_TARGETS, _>(target),
        }
    }

    pub(super) fn depth(&self) -> DepthRequest {
        let get = |state: usize| self.render[state];
        let front = StencilSide {
            fail: get(render::STENCIL_FAIL),
            depth_fail: get(render::STENCIL_DEPTH_FAIL),
            pass: get(render::STENCIL_PASS),
            compare: get(render::STENCIL_COMPARE),
        };
        let back = if self.is_on(render::TWO_SIDED_STENCIL) {
            StencilSide {
                fail: get(render::BACK_STENCIL),
                depth_fail: get(render::BACK_STENCIL + 1),
                pass: get(render::BACK_STENCIL + 2),
                compare: get(render::BACK_STENCIL + 3),
            }
        } else {
            front
        };
        DepthRequest {
            is_tested: get(render::DEPTH_TEST),
            is_written: get(render::DEPTH_WRITE),
            compare: get(render::DEPTH_COMPARE),
            has_stencil: get(render::STENCIL_TEST),
            has_front: 1,
            has_back: 1,
            stencil_masks: [
                get(render::STENCIL_READ_MASK) as u8,
                get(render::STENCIL_WRITE_MASK) as u8,
                0,
                0,
            ],
            front,
            back,
        }
    }

    pub(super) fn raster(&self, depth_step: f32, clips_depth: bool) -> RasterRequest {
        const SOLID: u32 = 3;
        const WIREFRAME: u32 = 2;
        RasterRequest {
            fill: if self.render[render::FILL] == WIREFRAME {
                WIREFRAME
            } else {
                SOLID
            },
            cull: self.render[render::CULL],
            front_is_counter_clockwise: 0,
            bias: (self.real(render::DEPTH_BIAS) / depth_step).round() as i32,
            bias_clamp: 0.0,
            bias_slope: self.real(render::SLOPE_BIAS),
            clips_depth: clips_depth.into(),
            has_scissor: self.render[render::SCISSORS],
            is_multisampled: self.render[render::SAMPLES],
            has_smooth_lines: 0,
            forced_samples: 0,
            is_conservative: 0,
        }
    }

    pub(super) fn sampler(&self, slot: usize, compares: bool) -> SamplerKey {
        const LINEAR: u32 = 2;
        const LINEAR_LEVELS: u32 = 0x01;
        const LINEAR_NEAR: u32 = 0x04;
        const LINEAR_FAR: u32 = 0x10;
        const ANISOTROPIC: u32 = 0x55;
        const COMPARES: u32 = 0x80;
        const TO_BORDER: u32 = 4;
        const LESS_OR_EQUAL: u32 = 4;
        const GREATEST_LEVEL: f32 = 1000.0;
        const ONLY_FIRST: f32 = 0.25;
        let states = &self.stages[slot];
        let [near, far, levels] =
            [stage::NEAR_FILTER, stage::FAR_FILTER, stage::LEVEL_FILTER].map(|state| states[state]);
        let anisotropy = states[stage::ANISOTROPY];
        let mut filter = 0;
        if near >= LINEAR {
            filter |= LINEAR_NEAR;
        }
        if far >= LINEAR {
            filter |= LINEAR_FAR;
        }
        if levels >= LINEAR {
            filter |= LINEAR_LEVELS;
        }
        let is_anisotropic = far > LINEAR && anisotropy > 1;
        if is_anisotropic {
            filter |= ANISOTROPIC & !LINEAR_LEVELS;
        }
        if compares {
            filter |= COMPARES;
        }
        let address = [stage::ADDRESS_U, stage::ADDRESS_V, stage::ADDRESS_W]
            .map(|state| states[state].clamp(1, 5));
        let border = if address.contains(&TO_BORDER) {
            color_of(states[stage::BORDER]).map(f32::to_bits)
        } else {
            [0; 4]
        };
        let first = states[stage::FIRST_LEVEL] as f32;
        SamplerKey {
            filter,
            address,
            bias: states[stage::LEVEL_BIAS],
            anisotropy: if is_anisotropic { anisotropy } else { 1 },
            compare: if compares { LESS_OR_EQUAL } else { 0 },
            border,
            least_level: first.to_bits(),
            greatest_level: if levels == 0 {
                (first + ONLY_FIRST).to_bits()
            } else {
                GREATEST_LEVEL.to_bits()
            },
        }
    }
}

pub(super) fn depth_step(format: &Format) -> f32 {
    const BITS_OF_REALS: i32 = 23;
    let bits = match format.raw {
        _ if format.is_real_for_24_bits() => 24,
        vk::Format::D16_UNORM => 16,
        vk::Format::D24_UNORM_S8_UINT => 24,
        _ => BITS_OF_REALS,
    };
    2f32.powi(-bits)
}
