use ash::vk::{self, Format as F};

use super::{Device, Error, Slice};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Coding {
    Unorm,
    Snorm,
    Uint,
    Sint,
    Float,
    Positive,
}

struct Layout {
    coding: Coding,
    parts: &'static [(usize, u32)],
}

fn layout(format: F) -> Option<Layout> {
    use Coding::{Float, Positive, Sint, Snorm, Uint, Unorm};
    const FOUR_WORDS: &[(usize, u32)] = &[(0, 32), (1, 32), (2, 32), (3, 32)];
    const FOUR_HALVES: &[(usize, u32)] = &[(0, 16), (1, 16), (2, 16), (3, 16)];
    const TWO_WORDS: &[(usize, u32)] = &[(0, 32), (1, 32)];
    const FOUR_BYTES: &[(usize, u32)] = &[(0, 8), (1, 8), (2, 8), (3, 8)];
    const TURNED_BYTES: &[(usize, u32)] = &[(2, 8), (1, 8), (0, 8), (3, 8)];
    const TENS: &[(usize, u32)] = &[(0, 10), (1, 10), (2, 10), (3, 2)];
    const SMALL: &[(usize, u32)] = &[(0, 11), (1, 11), (2, 10)];
    const TWO_HALVES: &[(usize, u32)] = &[(0, 16), (1, 16)];
    const TWO_BYTES: &[(usize, u32)] = &[(0, 8), (1, 8)];
    let (coding, parts): (Coding, &'static [(usize, u32)]) = match format {
        F::R32G32B32A32_SFLOAT => (Float, FOUR_WORDS),
        F::R32G32B32A32_UINT => (Uint, FOUR_WORDS),
        F::R32G32B32A32_SINT => (Sint, FOUR_WORDS),
        F::R16G16B16A16_SFLOAT => (Float, FOUR_HALVES),
        F::R16G16B16A16_UNORM => (Unorm, FOUR_HALVES),
        F::R16G16B16A16_UINT => (Uint, FOUR_HALVES),
        F::R16G16B16A16_SNORM => (Snorm, FOUR_HALVES),
        F::R16G16B16A16_SINT => (Sint, FOUR_HALVES),
        F::R32G32_SFLOAT => (Float, TWO_WORDS),
        F::R32G32_UINT => (Uint, TWO_WORDS),
        F::R32G32_SINT => (Sint, TWO_WORDS),
        F::A2B10G10R10_UNORM_PACK32 => (Unorm, TENS),
        F::A2B10G10R10_UINT_PACK32 => (Uint, TENS),
        F::B10G11R11_UFLOAT_PACK32 => (Positive, SMALL),
        F::R8G8B8A8_UNORM | F::R8G8B8A8_SRGB => (Unorm, FOUR_BYTES),
        F::R8G8B8A8_UINT => (Uint, FOUR_BYTES),
        F::R8G8B8A8_SNORM => (Snorm, FOUR_BYTES),
        F::R8G8B8A8_SINT => (Sint, FOUR_BYTES),
        F::B8G8R8A8_UNORM | F::B8G8R8A8_SRGB => (Unorm, TURNED_BYTES),
        F::R16G16_SFLOAT => (Float, TWO_HALVES),
        F::R16G16_UNORM => (Unorm, TWO_HALVES),
        F::R16G16_UINT => (Uint, TWO_HALVES),
        F::R16G16_SNORM => (Snorm, TWO_HALVES),
        F::R16G16_SINT => (Sint, TWO_HALVES),
        F::R32_SFLOAT => (Float, &[(0, 32)]),
        F::R32_UINT => (Uint, &[(0, 32)]),
        F::R32_SINT => (Sint, &[(0, 32)]),
        F::R8G8_UNORM => (Unorm, TWO_BYTES),
        F::R8G8_UINT => (Uint, TWO_BYTES),
        F::R8G8_SNORM => (Snorm, TWO_BYTES),
        F::R8G8_SINT => (Sint, TWO_BYTES),
        F::R16_SFLOAT => (Float, &[(0, 16)]),
        F::R16_UNORM => (Unorm, &[(0, 16)]),
        F::R16_UINT => (Uint, &[(0, 16)]),
        F::R16_SNORM => (Snorm, &[(0, 16)]),
        F::R16_SINT => (Sint, &[(0, 16)]),
        F::R8_UNORM => (Unorm, &[(0, 8)]),
        F::R8_UINT => (Uint, &[(0, 8)]),
        F::R8_SNORM => (Snorm, &[(0, 8)]),
        F::R8_SINT => (Sint, &[(0, 8)]),
        F::A8_UNORM_KHR => (Unorm, &[(3, 8)]),
        F::R5G6B5_UNORM_PACK16 => (Unorm, &[(2, 5), (1, 6), (0, 5)]),
        F::A1R5G5B5_UNORM_PACK16 => (Unorm, &[(2, 5), (1, 5), (0, 5), (3, 1)]),
        F::A4R4G4B4_UNORM_PACK16 => (Unorm, &[(2, 4), (1, 4), (0, 4), (3, 4)]),
        _ => return None,
    };
    Some(Layout { coding, parts })
}

const SMALL_EXPONENT_BITS: u32 = 5;
const SMALL_BIAS: i32 = 15;

fn to_small(value: f32, mantissa: u32, is_signed: bool) -> u32 {
    let sign = if is_signed && value.is_sign_negative() {
        1 << (mantissa + SMALL_EXPONENT_BITS)
    } else {
        0
    };
    let infinity = ((1 << SMALL_EXPONENT_BITS) - 1) << mantissa;
    if value.is_nan() {
        return sign | infinity | 1;
    }
    let size = if is_signed {
        value.abs()
    } else {
        value.max(0.0)
    };
    let one = (1u32 << mantissa) as f32;
    let exponent = (size.to_bits() >> 23) as i32 - 127;
    let bits = if size.is_infinite() || exponent > SMALL_BIAS {
        infinity
    } else if exponent < 1 - SMALL_BIAS {
        (size * 2f32.powi(SMALL_BIAS - 1) * one) as u32
    } else {
        let parts = (size / 2f32.powi(exponent) * one) as u32;
        (((exponent + SMALL_BIAS - 1) as u32) << mantissa) + parts
    };
    sign | bits.min(infinity)
}

fn of_small(bits: u32, mantissa: u32, is_signed: bool) -> f32 {
    let sign = if is_signed && bits >> (mantissa + SMALL_EXPONENT_BITS) & 1 != 0 {
        -1.0
    } else {
        1.0
    };
    let most = (1 << SMALL_EXPONENT_BITS) - 1;
    let exponent = (bits >> mantissa & most) as i32;
    let part = (bits & ((1 << mantissa) - 1)) as f32 / (1u32 << mantissa) as f32;
    let size = if exponent == 0 {
        part * 2f32.powi(1 - SMALL_BIAS)
    } else if exponent == most as i32 {
        if part == 0.0 { f32::INFINITY } else { f32::NAN }
    } else {
        (1.0 + part) * 2f32.powi(exponent - SMALL_BIAS)
    };
    sign * size
}

fn mask(bits: u32) -> u32 {
    u32::MAX >> (32 - bits)
}

impl Coding {
    fn encode(self, value: f32, bits: u32) -> u32 {
        match self {
            Self::Unorm => (value.clamp(0.0, 1.0) * mask(bits) as f32).round_ties_even() as u32,
            Self::Snorm => {
                let most = mask(bits - 1) as f32;
                (value.clamp(-1.0, 1.0) * most).round_ties_even() as i32 as u32
            }
            Self::Uint => (value as u32).min(mask(bits)),
            Self::Sint => {
                let most = mask(bits - 1) as i32;
                (value as i32).clamp(-most - 1, most) as u32
            }
            Self::Float if bits == 32 => value.to_bits(),
            Self::Float => to_small(value, bits - SMALL_EXPONENT_BITS - 1, true),
            Self::Positive => to_small(value, bits - SMALL_EXPONENT_BITS, false),
        }
    }

    fn decode(self, value: u32, bits: u32) -> u32 {
        let signed = (value << (32 - bits)) as i32 >> (32 - bits);
        match self {
            Self::Unorm => (value as f32 / mask(bits) as f32).to_bits(),
            Self::Snorm => (signed as f32 / mask(bits - 1) as f32).max(-1.0).to_bits(),
            Self::Uint => value,
            Self::Sint => signed as u32,
            Self::Float if bits == 32 => value,
            Self::Float => of_small(value, bits - SMALL_EXPONENT_BITS - 1, true).to_bits(),
            Self::Positive => of_small(value, bits - SMALL_EXPONENT_BITS, false).to_bits(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum ClearValue {
    Bits([u32; 4]),
    Numbers([f32; 4]),
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Texel {
    bits: u128,
    len: usize,
}

impl ClearValue {
    pub(crate) fn texel(self, format: F) -> Texel {
        let Some(Layout { coding, parts }) = layout(format) else {
            let word = match self {
                Self::Bits(words) => words[0],
                Self::Numbers(numbers) => numbers[0].to_bits(),
            };
            return Texel {
                bits: word.into(),
                len: size_of::<u32>(),
            };
        };
        let mut texel = 0;
        let mut at = 0;
        for &(component, bits) in parts {
            let value = match self {
                Self::Bits(words) => words[component],
                Self::Numbers(numbers) => coding.encode(numbers[component], bits),
            };
            texel |= u128::from(value & mask(bits)) << at;
            at += bits;
        }
        Texel {
            bits: texel,
            len: at as usize / 8,
        }
    }
}

impl Texel {
    fn color(self, format: F) -> vk::ClearColorValue {
        let mut words = [0, 0, 0, 0];
        if let Some(Layout { coding, parts }) = layout(format) {
            let mut at = 0;
            for &(component, bits) in parts {
                let value = (self.bits >> at) as u32 & mask(bits);
                words[component] = coding.decode(value, bits);
                at += bits;
            }
        }
        vk::ClearColorValue { uint32: words }
    }

    fn fill(self, slice: &Slice, len: usize) {
        let bytes = self.bits.to_le_bytes();
        let to = unsafe { std::slice::from_raw_parts_mut(slice.mapped, len) };
        for texel in to.chunks_mut(self.len) {
            texel.copy_from_slice(&bytes[..texel.len()]);
        }
    }

    pub(crate) fn fill_buffer(
        self,
        device: &Device,
        commands: vk::CommandBuffer,
        (buffer, offset, len): (vk::Buffer, u64, u64),
        mut scratch: impl FnMut(u64) -> Result<Slice, Error>,
    ) -> Result<(), Error> {
        const WORD_LEN: usize = size_of::<u32>();
        const CHUNK_LEN: u64 = 0xc000;
        let raw = &device.raw;
        let is_even = offset.is_multiple_of(WORD_LEN as u64) && len.is_multiple_of(WORD_LEN as u64);
        if self.len <= WORD_LEN && is_even {
            let mut word = self.bits as u32;
            for have in [1, 2] {
                if self.len <= have {
                    word |= word << (have * 8);
                }
            }
            unsafe { raw.cmd_fill_buffer(commands, buffer, offset, len, word) };
            return Ok(());
        }
        if len == 0 {
            return Ok(());
        }
        let chunk = len.min(CHUNK_LEN);
        let slice = scratch(chunk)?;
        self.fill(&slice, chunk as usize);
        let copies: Vec<_> = (0..len.div_ceil(chunk))
            .map(|index| vk::BufferCopy {
                src_offset: slice.offset,
                dst_offset: offset + index * chunk,
                size: chunk.min(len - index * chunk),
            })
            .collect();
        unsafe { raw.cmd_copy_buffer(commands, slice.buffer, buffer, &copies) };
        Ok(())
    }

    pub(crate) fn fill_image(
        self,
        device: &Device,
        commands: vk::CommandBuffer,
        target: &ImagePart,
        areas: &[vk::Rect2D],
        mut scratch: impl FnMut(u64) -> Result<Slice, Error>,
    ) -> Result<(), Error> {
        let raw = &device.raw;
        let layout = vk::ImageLayout::GENERAL;
        if areas.is_empty() {
            let color = self.color(target.format);
            let ranges = [target.range];
            unsafe { raw.cmd_clear_color_image(commands, target.image, layout, &color, &ranges) };
            return Ok(());
        }
        for area in areas {
            let texels = u64::from(area.extent.width) * u64::from(area.extent.height);
            let len = texels * u64::from(target.extent.depth) * self.len as u64;
            if len == 0 {
                continue;
            }
            let slice = scratch(len)?;
            self.fill(&slice, len as usize);
            let copies: Vec<_> = (0..target.range.layer_count)
                .map(|layer| vk::BufferImageCopy {
                    buffer_offset: slice.offset,
                    buffer_row_length: 0,
                    buffer_image_height: 0,
                    image_subresource: vk::ImageSubresourceLayers {
                        aspect_mask: target.range.aspect_mask,
                        mip_level: target.range.base_mip_level,
                        base_array_layer: target.range.base_array_layer + layer,
                        layer_count: 1,
                    },
                    image_offset: vk::Offset3D {
                        x: area.offset.x,
                        y: area.offset.y,
                        z: 0,
                    },
                    image_extent: vk::Extent3D {
                        depth: target.extent.depth,
                        ..area.extent.into()
                    },
                })
                .collect();
            unsafe {
                raw.cmd_copy_buffer_to_image(commands, slice.buffer, target.image, layout, &copies);
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ImagePart {
    pub(crate) image: vk::Image,
    pub(crate) format: F,
    pub(crate) range: vk::ImageSubresourceRange,
    pub(crate) extent: vk::Extent3D,
}
