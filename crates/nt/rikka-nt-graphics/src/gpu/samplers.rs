use ash::vk;
use rikka_sync::Mutex;
use rustc_hash::FxHashMap;

use super::{Device, Error};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct SamplerKey {
    pub(crate) filter: u32,
    pub(crate) address: [u32; 3],
    pub(crate) bias: u32,
    pub(crate) anisotropy: u32,
    pub(crate) compare: u32,
    pub(crate) border: [u32; 4],
    pub(crate) least_level: u32,
    pub(crate) greatest_level: u32,
}

pub(super) type Samplers = Mutex<FxHashMap<SamplerKey, vk::Sampler>>;

pub(crate) fn compare(number: u32) -> vk::CompareOp {
    match number {
        1 => vk::CompareOp::NEVER,
        2 => vk::CompareOp::LESS,
        3 => vk::CompareOp::EQUAL,
        4 => vk::CompareOp::LESS_OR_EQUAL,
        5 => vk::CompareOp::GREATER,
        6 => vk::CompareOp::NOT_EQUAL,
        7 => vk::CompareOp::GREATER_OR_EQUAL,
        _ => vk::CompareOp::ALWAYS,
    }
}

fn address(mode: u32) -> vk::SamplerAddressMode {
    match mode {
        2 => vk::SamplerAddressMode::MIRRORED_REPEAT,
        3 => vk::SamplerAddressMode::CLAMP_TO_EDGE,
        4 => vk::SamplerAddressMode::CLAMP_TO_BORDER,
        5 => vk::SamplerAddressMode::MIRROR_CLAMP_TO_EDGE,
        _ => vk::SamplerAddressMode::REPEAT,
    }
}

impl Device {
    pub(crate) fn sampler(&self, asked: &SamplerKey) -> Result<vk::Sampler, Error> {
        let mut samplers = self.samplers.lock();
        if let Some(known) = samplers.get(asked) {
            return Ok(*known);
        }
        let made = self.make_sampler(asked)?;
        samplers.insert(*asked, made);
        Ok(made)
    }

    fn make_sampler(&self, asked: &SamplerKey) -> Result<vk::Sampler, Error> {
        const LINEAR_MIP: u32 = 0x01;
        const LINEAR_MAG: u32 = 0x04;
        const LINEAR_MIN: u32 = 0x10;
        const ANISOTROPIC: u32 = 0x40;
        const REDUCTION: u32 = 0x180;
        const COMPARES: u32 = 0x080;
        const MINIMUM: u32 = 0x100;
        const MAXIMUM: u32 = 0x180;
        const GREATEST_BIAS: f32 = 15.99;
        let filter = |bit: u32| {
            if asked.filter & bit != 0 {
                vk::Filter::LINEAR
            } else {
                vk::Filter::NEAREST
            }
        };
        let reduction = asked.filter & REDUCTION;
        let is_anisotropic = asked.filter & ANISOTROPIC != 0 && asked.anisotropy > 1;
        let color = vk::ClearColorValue {
            float32: asked.border.map(f32::from_bits),
        };
        let mut border =
            vk::SamplerCustomBorderColorCreateInfoEXT::default().custom_border_color(color);
        let mut mode =
            vk::SamplerReductionModeCreateInfo::default().reduction_mode(if reduction == MAXIMUM {
                vk::SamplerReductionMode::MAX
            } else {
                vk::SamplerReductionMode::MIN
            });
        let modes = asked.address.map(address);
        let bias = f32::from_bits(asked.bias).clamp(-GREATEST_BIAS, GREATEST_BIAS);
        let mut information = vk::SamplerCreateInfo::default()
            .mag_filter(filter(LINEAR_MAG))
            .min_filter(filter(LINEAR_MIN))
            .mipmap_mode(if asked.filter & LINEAR_MIP != 0 {
                vk::SamplerMipmapMode::LINEAR
            } else {
                vk::SamplerMipmapMode::NEAREST
            })
            .address_mode_u(modes[0])
            .address_mode_v(modes[1])
            .address_mode_w(modes[2])
            .mip_lod_bias(bias)
            .anisotropy_enable(is_anisotropic)
            .max_anisotropy(asked.anisotropy.clamp(1, 16) as f32)
            .compare_enable(reduction == COMPARES)
            .compare_op(compare(asked.compare))
            .min_lod(f32::from_bits(asked.least_level).max(0.0))
            .max_lod(f32::from_bits(asked.greatest_level).max(0.0));
        if modes.contains(&vk::SamplerAddressMode::CLAMP_TO_BORDER) {
            let one = 1f32.to_bits();
            information = match asked.border {
                [0, 0, 0, 0] => information.border_color(vk::BorderColor::FLOAT_TRANSPARENT_BLACK),
                [0, 0, 0, alpha] if alpha == one => {
                    information.border_color(vk::BorderColor::FLOAT_OPAQUE_BLACK)
                }
                color if color == [one; 4] => {
                    information.border_color(vk::BorderColor::FLOAT_OPAQUE_WHITE)
                }
                _ => information
                    .border_color(vk::BorderColor::FLOAT_CUSTOM_EXT)
                    .push_next(&mut border),
            };
        }
        if matches!(reduction, MINIMUM | MAXIMUM) {
            information = information.push_next(&mut mode);
        }
        Ok(unsafe { self.raw.create_sampler(&information, None)? })
    }
}
