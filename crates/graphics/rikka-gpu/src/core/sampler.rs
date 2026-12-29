use rikka_vulkan::{Device, vk};

use crate::error::Result;

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
#[repr(u32)]
pub enum Filtering {
    #[default]
    LinearRepeat = 0,
    LinearClamp = 1,
    NearestRepeat = 2,
    NearestClamp = 3,
    AnisotropicRepeat = 4,
}

impl Filtering {
    pub const COUNT: usize = 5;

    pub fn slot(self) -> u32 {
        self as u32
    }
}

pub const SLOT_SHADOW: u32 = Filtering::COUNT as u32;

pub const SLOT_DEPTH_REDUCE: u32 = SLOT_SHADOW + 1;

pub(crate) const SAMPLERS: u32 = SLOT_DEPTH_REDUCE + 1;

const LARGEST_ANISOTROPY: f32 = 16.0;

/// Writes the sampler of every slot to the place it has in the heap.
pub(crate) fn write_samplers(
    device: &Device,
    max_anisotropy: f32,
    places: &[vk::HostAddressRangeEXT<'_>; SAMPLERS as usize],
) -> Result<()> {
    let filtered = |filter, address| {
        let is_linear = filter == vk::Filter::LINEAR;
        vk::SamplerCreateInfo::default()
            .mag_filter(filter)
            .min_filter(filter)
            .mipmap_mode(match is_linear {
                true => vk::SamplerMipmapMode::LINEAR,
                false => vk::SamplerMipmapMode::NEAREST,
            })
            .address_mode_u(address)
            .address_mode_v(address)
            .address_mode_w(address)
            .max_lod(match is_linear {
                true => vk::LOD_CLAMP_NONE,
                false => 0.0,
            })
    };
    let repeat = vk::SamplerAddressMode::REPEAT;
    let clamp = vk::SamplerAddressMode::CLAMP_TO_EDGE;
    let shadow = filtered(vk::Filter::LINEAR, vk::SamplerAddressMode::CLAMP_TO_BORDER)
        .mipmap_mode(vk::SamplerMipmapMode::NEAREST)
        .max_lod(0.0)
        .border_color(vk::BorderColor::FLOAT_OPAQUE_BLACK)
        .compare_enable(true)
        .compare_op(vk::CompareOp::GREATER_OR_EQUAL);
    let mut smallest =
        vk::SamplerReductionModeCreateInfo::default().reduction_mode(vk::SamplerReductionMode::MIN);
    let reduce = filtered(vk::Filter::LINEAR, clamp)
        .mipmap_mode(vk::SamplerMipmapMode::NEAREST)
        .push_next(&mut smallest);
    let samplers = [
        filtered(vk::Filter::LINEAR, repeat),
        filtered(vk::Filter::LINEAR, clamp),
        filtered(vk::Filter::NEAREST, repeat),
        filtered(vk::Filter::NEAREST, clamp),
        filtered(vk::Filter::LINEAR, repeat)
            .anisotropy_enable(true)
            .max_anisotropy(max_anisotropy.min(LARGEST_ANISOTROPY)),
        shadow,
        reduce,
    ];
    unsafe { device.write_sampler_descriptors(&samplers, places)? };
    Ok(())
}
