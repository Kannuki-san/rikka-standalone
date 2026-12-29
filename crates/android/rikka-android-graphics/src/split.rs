use std::collections::BTreeMap;
use std::ffi::c_void;

use ash::vk::{self, Handle as _};
use rikka_android_gralloc::Description;
use rikka_sync::RwLock;

use crate::device::device;
use crate::images::in_chain;

static FORMATS: RwLock<BTreeMap<u64, vk::Format>> = RwLock::new(BTreeMap::new());

const LARGE_ROWS: u32 = 720;

/// How the samples of a picture in luma and chroma stand for colours.
pub(crate) struct Coding {
    pub(crate) model: vk::SamplerYcbcrModelConversion,
    pub(crate) range: vk::SamplerYcbcrRange,
}

impl Coding {
    pub(crate) fn of(description: &Description, dataspace: i32) -> Self {
        const JFIF: i32 = 0x101;
        const BT709: i32 = 0x104;
        const BT709_STANDARD: i32 = 1;
        const BT2020_STANDARDS: [i32; 2] = [6, 7];
        const FULL_RANGE: i32 = 1;
        let standard = dataspace >> 16 & 0x3f;
        let range = dataspace >> 27 & 0x7;
        let is_unsaid = standard == 0 && ![JFIF, BT709].contains(&dataspace);
        let is_large = description.height >= LARGE_ROWS;
        let model = match standard {
            _ if BT2020_STANDARDS.contains(&standard) => {
                vk::SamplerYcbcrModelConversion::YCBCR_2020
            }
            BT709_STANDARD => vk::SamplerYcbcrModelConversion::YCBCR_709,
            _ if dataspace == BT709 || is_unsaid && is_large => {
                vk::SamplerYcbcrModelConversion::YCBCR_709
            }
            _ => vk::SamplerYcbcrModelConversion::YCBCR_601,
        };
        let range = match range == FULL_RANGE || dataspace == JFIF {
            true => vk::SamplerYcbcrRange::ITU_FULL,
            false => vk::SamplerYcbcrRange::ITU_NARROW,
        };
        Self { model, range }
    }
}

pub(crate) fn remember(image: vk::Image, format: vk::Format) {
    FORMATS.write().insert(image.as_raw(), format);
}

pub(crate) fn forget(image: vk::Image) {
    if FORMATS.read().contains_key(&image.as_raw()) {
        FORMATS.write().remove(&image.as_raw());
    }
}

/// The format of an image that programs only know as a foreign one.
pub(crate) fn format(image: vk::Image) -> Option<vk::Format> {
    FORMATS.read().get(&image.as_raw()).copied()
}

pub(crate) unsafe extern "system" fn conversion(
    handle: vk::Device,
    information: *const vk::SamplerYcbcrConversionCreateInfo<'_>,
    _: *const c_void,
    out: *mut vk::SamplerYcbcrConversion,
) -> vk::Result {
    let Some(device) = device(handle) else {
        return vk::Result::ERROR_DEVICE_LOST;
    };
    let given = unsafe { &*information };
    let foreign = unsafe {
        in_chain::<vk::ExternalFormatANDROID<'_>>(
            given.p_next,
            vk::StructureType::EXTERNAL_FORMAT_ANDROID,
        )
    };
    let foreign = foreign.map(|foreign| unsafe { (*foreign).external_format });
    let format = match foreign {
        Some(format @ 1..) => vk::Format::from_raw(format as i32),
        _ => given.format,
    };
    let plain = vk::SamplerYcbcrConversionCreateInfo {
        p_next: std::ptr::null(),
        format,
        ..*given
    };
    unsafe {
        (device.fns.fp_v1_1().create_sampler_ycbcr_conversion)(
            handle,
            &plain,
            std::ptr::null(),
            out,
        )
    }
}
