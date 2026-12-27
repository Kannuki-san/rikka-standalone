use ash::vk;
use rikka_nt_abi::NtStatus;
use rikka_nt_kernel::subsystem::User;

pub(in crate::driver) use crate::gpu::compare;
use crate::gpu::{Descriptor, Device, Error, Format, SamplerKey};
use crate::kmt::structures;

pub(in crate::driver) const TARGETS: usize = 8;

structures! {
    TargetBlend {
        is_enabled: u32,
        has_logic: u32,
        source: u32,
        destination: u32,
        operation: u32,
        source_alpha: u32,
        destination_alpha: u32,
        operation_alpha: u32,
        logic: u32,
        mask: u32,
    }
    BlendRequest {
        covers_by_alpha: u32,
        is_independent: u32,
        targets: [TargetBlend; TARGETS],
    }
    StencilSide {
        fail: u32,
        depth_fail: u32,
        pass: u32,
        compare: u32,
    }
    DepthRequest {
        is_tested: u32,
        is_written: u32,
        compare: u32,
        has_stencil: u32,
        has_front: u32,
        has_back: u32,
        stencil_masks: [u8; 4],
        front: StencilSide,
        back: StencilSide,
    }
    RasterRequest {
        fill: u32,
        cull: u32,
        front_is_counter_clockwise: u32,
        bias: i32,
        bias_clamp: f32,
        bias_slope: f32,
        clips_depth: u32,
        has_scissor: u32,
        is_multisampled: u32,
        has_smooth_lines: u32,
        forced_samples: u32,
        is_conservative: u32,
    }
    SamplerRequest {
        words: [u32; 13],
    }
    InputElement {
        slot: u32,
        offset: u32,
        format: u32,
        class: u32,
        step: u32,
        register: u32,
    }
}

#[derive(Clone, Debug)]
pub(in crate::driver) struct Blend {
    pub(in crate::driver) covers_by_alpha: bool,
    pub(in crate::driver) logic: Option<vk::LogicOp>,
    pub(in crate::driver) enabled: [vk::Bool32; TARGETS],
    pub(in crate::driver) equations: [vk::ColorBlendEquationEXT; TARGETS],
    pub(in crate::driver) masks: [vk::ColorComponentFlags; TARGETS],
}

#[derive(Clone, Debug)]
pub(in crate::driver) struct InputLayout {
    pub(in crate::driver) attributes: Vec<Attribute>,
}

#[derive(Clone, Copy, Debug)]
pub(in crate::driver) struct Attribute {
    pub(in crate::driver) register: u32,
    pub(in crate::driver) slot: u32,
    pub(in crate::driver) offset: u32,
    pub(in crate::driver) format: vk::Format,
    pub(in crate::driver) step: Option<u32>,
}

impl Attribute {
    fn new(element: &InputElement) -> Option<Self> {
        let Some(format) = Format::color(element.format) else {
            tracing::warn!(format = element.format, "unknown vertex format");
            return None;
        };
        Some(Self {
            register: element.register,
            slot: element.slot,
            offset: element.offset,
            format: format.raw,
            step: (element.class != 0).then_some(element.step),
        })
    }
}

#[derive(Debug)]
pub(in crate::driver) struct Sampler {
    pub(in crate::driver) descriptor: Descriptor,
}

fn factor(number: u32) -> vk::BlendFactor {
    use vk::BlendFactor as B;
    match number {
        1 => B::ZERO,
        3 => B::SRC_COLOR,
        4 => B::ONE_MINUS_SRC_COLOR,
        5 => B::SRC_ALPHA,
        6 => B::ONE_MINUS_SRC_ALPHA,
        7 => B::DST_ALPHA,
        8 => B::ONE_MINUS_DST_ALPHA,
        9 => B::DST_COLOR,
        10 => B::ONE_MINUS_DST_COLOR,
        11 => B::SRC_ALPHA_SATURATE,
        14 => B::CONSTANT_COLOR,
        15 => B::ONE_MINUS_CONSTANT_COLOR,
        16 => B::SRC1_COLOR,
        17 => B::ONE_MINUS_SRC1_COLOR,
        18 => B::SRC1_ALPHA,
        19 => B::ONE_MINUS_SRC1_ALPHA,
        _ => B::ONE,
    }
}

fn operation(number: u32) -> vk::BlendOp {
    match number {
        2 => vk::BlendOp::SUBTRACT,
        3 => vk::BlendOp::REVERSE_SUBTRACT,
        4 => vk::BlendOp::MIN,
        5 => vk::BlendOp::MAX,
        _ => vk::BlendOp::ADD,
    }
}

fn logic(number: u32) -> vk::LogicOp {
    use vk::LogicOp as L;
    const OPERATIONS: [vk::LogicOp; 16] = [
        L::CLEAR,
        L::SET,
        L::COPY,
        L::COPY_INVERTED,
        L::NO_OP,
        L::INVERT,
        L::AND,
        L::NAND,
        L::OR,
        L::NOR,
        L::XOR,
        L::EQUIVALENT,
        L::AND_REVERSE,
        L::AND_INVERTED,
        L::OR_REVERSE,
        L::OR_INVERTED,
    ];
    OPERATIONS.get(number as usize).copied().unwrap_or(L::COPY)
}

impl Blend {
    pub(in crate::driver) fn new(asked: &BlendRequest) -> Self {
        let target =
            |index: usize| &asked.targets[if asked.is_independent != 0 { index } else { 0 }];
        let all: [usize; TARGETS] = std::array::from_fn(|index| index);
        Self {
            covers_by_alpha: asked.covers_by_alpha != 0,
            logic: (asked.targets[0].has_logic != 0).then(|| logic(asked.targets[0].logic)),
            enabled: all.map(|index| target(index).is_enabled),
            equations: all.map(|index| {
                let target = target(index);
                vk::ColorBlendEquationEXT::default()
                    .src_color_blend_factor(factor(target.source))
                    .dst_color_blend_factor(factor(target.destination))
                    .color_blend_op(operation(target.operation))
                    .src_alpha_blend_factor(factor(target.source_alpha))
                    .dst_alpha_blend_factor(factor(target.destination_alpha))
                    .alpha_blend_op(operation(target.operation_alpha))
            }),
            masks: all.map(|index| vk::ColorComponentFlags::from_raw(target(index).mask & 0xf)),
        }
    }
}

impl Blend {
    pub(in crate::driver) fn has_second_color(&self) -> bool {
        let is_second = |factor: vk::BlendFactor| {
            matches!(
                factor,
                vk::BlendFactor::SRC1_COLOR
                    | vk::BlendFactor::ONE_MINUS_SRC1_COLOR
                    | vk::BlendFactor::SRC1_ALPHA
                    | vk::BlendFactor::ONE_MINUS_SRC1_ALPHA
            )
        };
        let equation = &self.equations[0];
        self.enabled[0] != vk::FALSE
            && [
                equation.src_color_blend_factor,
                equation.dst_color_blend_factor,
                equation.src_alpha_blend_factor,
                equation.dst_alpha_blend_factor,
            ]
            .into_iter()
            .any(is_second)
    }
}

impl Default for Blend {
    fn default() -> Self {
        Self {
            covers_by_alpha: false,
            logic: None,
            enabled: [vk::FALSE; TARGETS],
            equations: [vk::ColorBlendEquationEXT::default(); TARGETS],
            masks: [vk::ColorComponentFlags::RGBA; TARGETS],
        }
    }
}

impl Default for DepthRequest {
    fn default() -> Self {
        const KEEP: u32 = 1;
        const LESS: u32 = 2;
        const ALWAYS: u32 = 8;
        let side = StencilSide {
            fail: KEEP,
            depth_fail: KEEP,
            pass: KEEP,
            compare: ALWAYS,
        };
        Self {
            is_tested: 1,
            is_written: 1,
            compare: LESS,
            has_stencil: 0,
            has_front: 1,
            has_back: 1,
            stencil_masks: [0xff, 0xff, 0, 0],
            front: side,
            back: side,
        }
    }
}

impl Default for RasterRequest {
    fn default() -> Self {
        const SOLID: u32 = 3;
        const BACK: u32 = 3;
        Self {
            fill: SOLID,
            cull: BACK,
            front_is_counter_clockwise: 0,
            bias: 0,
            bias_clamp: 0.0,
            bias_slope: 0.0,
            clips_depth: 1,
            has_scissor: 0,
            is_multisampled: 0,
            has_smooth_lines: 0,
            forced_samples: 0,
            is_conservative: 0,
        }
    }
}

pub(in crate::driver) fn stencil(number: u32) -> vk::StencilOp {
    use vk::StencilOp as S;
    match number {
        2 => S::ZERO,
        3 => S::REPLACE,
        4 => S::INCREMENT_AND_CLAMP,
        5 => S::DECREMENT_AND_CLAMP,
        6 => S::INVERT,
        7 => S::INCREMENT_AND_WRAP,
        8 => S::DECREMENT_AND_WRAP,
        _ => S::KEEP,
    }
}

impl Sampler {
    pub(in crate::driver) fn new(device: &Device, asked: &SamplerKey) -> Result<Self, Error> {
        let raw = device.sampler(asked)?;
        Ok(Self {
            descriptor: device.descriptors.sampler(&raw),
        })
    }
}

impl InputLayout {
    pub(in crate::driver) fn read(
        elements: User<InputElement>,
        count: u32,
    ) -> Result<Self, NtStatus> {
        let attributes = (0..count as usize)
            .filter_map(|index| {
                let element = elements.at(index).read();
                element.map(|element| Attribute::new(&element)).transpose()
            })
            .collect::<Result<_, _>>()?;
        Ok(Self { attributes })
    }

    pub(in crate::driver) fn describe(
        &self,
        strides: &[u32],
    ) -> (
        Vec<vk::VertexInputBindingDescription2EXT<'static>>,
        Vec<vk::VertexInputAttributeDescription2EXT<'static>>,
    ) {
        let mut bindings: Vec<vk::VertexInputBindingDescription2EXT<'static>> = Vec::new();
        let mut attributes = Vec::with_capacity(self.attributes.len());
        for attribute in &self.attributes {
            let slot = attribute.slot;
            if !bindings.iter().any(|binding| binding.binding == slot) {
                bindings.push(
                    vk::VertexInputBindingDescription2EXT::default()
                        .binding(slot)
                        .stride(strides.get(slot as usize).copied().unwrap_or(0))
                        .input_rate(if attribute.step.is_some() {
                            vk::VertexInputRate::INSTANCE
                        } else {
                            vk::VertexInputRate::VERTEX
                        })
                        .divisor(attribute.step.unwrap_or(1)),
                );
            }
            attributes.push(
                vk::VertexInputAttributeDescription2EXT::default()
                    .location(attribute.register)
                    .binding(slot)
                    .format(attribute.format)
                    .offset(attribute.offset),
            );
        }
        (bindings, attributes)
    }
}

const _: () = assert!(size_of::<BlendRequest>() == 328);
const _: () = assert!(size_of::<DepthRequest>() == 60);

pub(in crate::driver) fn sampler_key(words: &[u32; 13]) -> SamplerKey {
    SamplerKey {
        filter: words[0],
        address: [words[1], words[2], words[3]],
        bias: words[4],
        anisotropy: words[5],
        compare: words[6],
        border: [words[7], words[8], words[9], words[10]],
        least_level: words[11],
        greatest_level: words[12],
    }
}

pub(in crate::driver) fn topology(number: u32) -> (vk::PrimitiveTopology, u32) {
    use vk::PrimitiveTopology as T;
    const FIRST_PATCH: u32 = 33;
    match number {
        1 => (T::POINT_LIST, 0),
        2 => (T::LINE_LIST, 0),
        3 => (T::LINE_STRIP, 0),
        5 => (T::TRIANGLE_STRIP, 0),
        6 => (T::TRIANGLE_FAN, 0),
        10 => (T::LINE_LIST_WITH_ADJACENCY, 0),
        11 => (T::LINE_STRIP_WITH_ADJACENCY, 0),
        12 => (T::TRIANGLE_LIST_WITH_ADJACENCY, 0),
        13 => (T::TRIANGLE_STRIP_WITH_ADJACENCY, 0),
        FIRST_PATCH..=64 => (T::PATCH_LIST, number - FIRST_PATCH + 1),
        _ => (T::TRIANGLE_LIST, 0),
    }
}
