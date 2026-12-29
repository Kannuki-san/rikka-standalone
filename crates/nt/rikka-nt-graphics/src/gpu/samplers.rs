use rikka_sync::Mutex;
use rikka_vulkan::vk;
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

impl SamplerKey {
    const NEAREST: u32 = 0;
    const LINEAR: u32 = 0x15;
    const TO_EDGE: u32 = 3;

    pub(crate) fn at_edge(is_linear: bool) -> Self {
        Self {
            filter: if is_linear {
                Self::LINEAR
            } else {
                Self::NEAREST
            },
            address: [Self::TO_EDGE; 3],
            ..Self::default()
        }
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
        let mut border;
        let mut mode;
        let mut information = asked.information(self.gpu.most_anisotropy());
        if let Some(color) = asked.custom_border() {
            border =
                vk::SamplerCustomBorderColorCreateInfoEXT::default().custom_border_color(color);
            information = information.push_next(&mut border);
        }
        if let Some(reduction) = asked.reduction() {
            mode = vk::SamplerReductionModeCreateInfo::default().reduction_mode(reduction);
            information = information.push_next(&mut mode);
        }
        Ok(unsafe { self.replaced.create_sampler(&information)? })
    }
}

impl SamplerKey {
    const REDUCTION: u32 = 0x180;

    pub(super) fn reduction(&self) -> Option<vk::SamplerReductionMode> {
        const MINIMUM: u32 = 0x100;
        const MAXIMUM: u32 = 0x180;
        match self.filter & Self::REDUCTION {
            MINIMUM => Some(vk::SamplerReductionMode::MIN),
            MAXIMUM => Some(vk::SamplerReductionMode::MAX),
            _ => None,
        }
    }

    fn border_color(&self) -> Option<vk::BorderColor> {
        let modes = self.address.map(address);
        if !modes.contains(&vk::SamplerAddressMode::CLAMP_TO_BORDER) {
            return None;
        }
        let one = 1f32.to_bits();
        Some(match self.border {
            [0, 0, 0, 0] => vk::BorderColor::FLOAT_TRANSPARENT_BLACK,
            [0, 0, 0, alpha] if alpha == one => vk::BorderColor::FLOAT_OPAQUE_BLACK,
            color if color == [one; 4] => vk::BorderColor::FLOAT_OPAQUE_WHITE,
            _ => vk::BorderColor::FLOAT_CUSTOM_EXT,
        })
    }

    pub(super) fn custom_border(&self) -> Option<vk::ClearColorValue> {
        let is_custom = self.border_color() == Some(vk::BorderColor::FLOAT_CUSTOM_EXT);
        is_custom.then(|| vk::ClearColorValue {
            float32: self.border.map(f32::from_bits),
        })
    }

    pub(super) fn information(&self, most_anisotropy: u32) -> vk::SamplerCreateInfo<'static> {
        const LINEAR_MIP: u32 = 0x01;
        const LINEAR_MAG: u32 = 0x04;
        const LINEAR_MIN: u32 = 0x10;
        const ANISOTROPIC: u32 = 0x40;
        const COMPARES: u32 = 0x080;
        const GREATEST_BIAS: f32 = 15.99;
        let filter = |bit: u32| {
            if self.filter & bit != 0 {
                vk::Filter::LINEAR
            } else {
                vk::Filter::NEAREST
            }
        };
        let anisotropy = self.anisotropy.clamp(1, most_anisotropy);
        let is_anisotropic = self.filter & ANISOTROPIC != 0 && anisotropy > 1;
        let modes = self.address.map(address);
        let bias = f32::from_bits(self.bias).clamp(-GREATEST_BIAS, GREATEST_BIAS);
        vk::SamplerCreateInfo::default()
            .mag_filter(filter(LINEAR_MAG))
            .min_filter(filter(LINEAR_MIN))
            .mipmap_mode(if self.filter & LINEAR_MIP != 0 {
                vk::SamplerMipmapMode::LINEAR
            } else {
                vk::SamplerMipmapMode::NEAREST
            })
            .address_mode_u(modes[0])
            .address_mode_v(modes[1])
            .address_mode_w(modes[2])
            .mip_lod_bias(bias)
            .anisotropy_enable(is_anisotropic)
            .max_anisotropy(anisotropy as f32)
            .compare_enable(self.filter & Self::REDUCTION == COMPARES)
            .compare_op(compare(self.compare))
            .min_lod(f32::from_bits(self.least_level).max(0.0))
            .max_lod(f32::from_bits(self.greatest_level).max(0.0))
            .border_color(self.border_color().unwrap_or_default())
    }
}
