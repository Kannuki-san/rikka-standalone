use rikka_nt_abi::NtStatus;
use rikka_nt_kernel::subsystem::User;
use rikka_nt_shader::legacy::{STAGES, ScreenCoordinates, ScreenVertices, Semantic, inputs, usage};
use rikka_vulkan::vk::Format as F;

use super::program::next_number;
use crate::driver::state::Attribute;

#[derive(Clone, Copy, Debug)]
pub(super) struct Element {
    stream: u32,
    offset: u32,
    kind: u8,
    pub(super) semantic: Semantic,
}

#[derive(Debug)]
pub(super) struct Declaration {
    pub(super) number: u64,
    pub(super) elements: Vec<Element>,
}

pub(super) const EMPTY_STREAM: u32 = 16;

impl Element {
    fn read(at: User<u64>) -> Result<Self, NtStatus> {
        let [a, b, c, d, kind, _, usage, index] = at.read()?.to_le_bytes();
        Ok(Self {
            stream: u16::from_le_bytes([a, b]).into(),
            offset: u16::from_le_bytes([c, d]).into(),
            kind,
            semantic: Semantic {
                usage: usage.into(),
                index: index.into(),
            },
        })
    }

    fn count(&self) -> u8 {
        match self.kind {
            0 => 1,
            1 | 6 | 9 | 11 | 15 => 2,
            2 | 13 | 14 => 3,
            _ => 4,
        }
    }

    fn format(&self) -> F {
        match self.kind {
            0 => F::R32_SFLOAT,
            1 => F::R32G32_SFLOAT,
            2 => F::R32G32B32_SFLOAT,
            4 => F::B8G8R8A8_UNORM,
            5 => F::R8G8B8A8_USCALED,
            6 => F::R16G16_SSCALED,
            7 => F::R16G16B16A16_SSCALED,
            8 => F::R8G8B8A8_UNORM,
            9 => F::R16G16_SNORM,
            10 => F::R16G16B16A16_SNORM,
            11 => F::R16G16_UNORM,
            12 => F::R16G16B16A16_UNORM,
            13 => F::A2B10G10R10_USCALED_PACK32,
            14 => F::A2B10G10R10_SNORM_PACK32,
            15 => F::R16G16_SFLOAT,
            16 => F::R16G16B16A16_SFLOAT,
            _ => F::R32G32B32A32_SFLOAT,
        }
    }
}

impl Declaration {
    pub(super) fn read(at: User<u64>, count: u32) -> Result<Self, NtStatus> {
        const MOST: u32 = 65;
        const UNUSED: u8 = 17;
        let elements = (0..count.min(MOST) as usize)
            .map(|index| Element::read(at.at(index)))
            .filter(|element| !matches!(element, Ok(Element { kind: UNUSED, .. })))
            .collect::<Result<Vec<_>, _>>()?;
        tracing::debug!(?elements, "declaration");
        Ok(Self {
            number: next_number(),
            elements,
        })
    }

    pub(super) fn find(&self, usage: u32, index: u32) -> Option<&Element> {
        let wanted = Semantic { usage, index };
        self.elements
            .iter()
            .find(|element| element.semantic == wanted)
    }

    pub(super) fn is_transformed(&self) -> bool {
        self.find(usage::TRANSFORMED_POSITION, 0).is_some()
    }

    pub(super) fn on_screen(&self, is_projected: impl Fn(usize) -> bool) -> ScreenVertices {
        let has = |usage: u32, index: u32| self.find(usage, index).is_some();
        ScreenVertices {
            has_colors: [has(usage::COLOR, 0), has(usage::COLOR, 1)],
            has_fog: has(usage::FOG, 0),
            has_point_size: has(usage::POINT_SIZE, 0),
            coordinates: std::array::from_fn(|index| ScreenCoordinates {
                count: self
                    .find(usage::COORDINATES, index as u32)
                    .map_or(0, Element::count),
                is_projected: is_projected(index),
            }),
        }
    }

    pub(super) fn attributes(
        &self,
        inputs: impl Iterator<Item = (u32, Semantic)>,
        steps: &[Option<u32>],
    ) -> Vec<Attribute> {
        let attribute = |(register, semantic): (u32, Semantic)| {
            let is_position = semantic.usage == usage::POSITION && semantic.index == 0;
            let found = self.find(semantic.usage, semantic.index).or_else(|| {
                self.find(usage::TRANSFORMED_POSITION, 0)
                    .filter(|_| is_position)
            });
            match found {
                Some(element) => Attribute {
                    register,
                    slot: element.stream,
                    offset: element.offset,
                    format: element.format(),
                    step: steps.get(element.stream as usize).copied().flatten(),
                },
                None => Attribute {
                    register,
                    slot: EMPTY_STREAM,
                    offset: 0,
                    format: F::R32G32B32A32_SFLOAT,
                    step: None,
                },
            }
        };
        inputs.map(attribute).collect()
    }
}

pub(super) fn screen_inputs() -> impl Iterator<Item = (u32, Semantic)> {
    let plain = [
        (inputs::POSITION, usage::POSITION, 0),
        (inputs::FOG, usage::FOG, 0),
        (inputs::POINT_SIZE, usage::POINT_SIZE, 0),
        (inputs::COLORS, usage::COLOR, 0),
        (inputs::COLORS + 1, usage::COLOR, 1),
    ];
    let coordinates =
        (0..STAGES as u32).map(|index| (inputs::COORDINATES + index, usage::COORDINATES, index));
    plain
        .into_iter()
        .chain(coordinates)
        .map(|(register, usage, index)| (register, Semantic { usage, index }))
}
