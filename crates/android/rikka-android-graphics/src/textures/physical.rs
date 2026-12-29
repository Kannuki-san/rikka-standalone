use std::collections::HashMap;

use ash::{
    khr,
    vk::{self, Handle as _},
};
use rikka_android_textures::Compressed;
use rikka_sync::Mutex;

use crate::commands::loaded;
use crate::images::in_chain;
use crate::instance::{current, device_extensions};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Missing {
    pub(crate) etc: bool,
    pub(crate) astc: bool,
}

static KNOWN: Mutex<Option<HashMap<u64, Missing>>> = Mutex::new(None);

const POSSIBLE: vk::FormatFeatureFlags = vk::FormatFeatureFlags::from_raw(
    vk::FormatFeatureFlags::SAMPLED_IMAGE.as_raw()
        | vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR.as_raw()
        | vk::FormatFeatureFlags::BLIT_SRC.as_raw()
        | vk::FormatFeatureFlags::TRANSFER_SRC.as_raw()
        | vk::FormatFeatureFlags::TRANSFER_DST.as_raw(),
);
const MADE_WITH: vk::ImageUsageFlags = vk::ImageUsageFlags::STORAGE;
const MADE_AS: vk::ImageCreateFlags = vk::ImageCreateFlags::from_raw(
    vk::ImageCreateFlags::MUTABLE_FORMAT.as_raw() | vk::ImageCreateFlags::EXTENDED_USAGE.as_raw(),
);

impl Missing {
    fn any(self) -> bool {
        self.etc || self.astc
    }

    pub(crate) fn stand_in(self, format: vk::Format) -> Option<Compressed> {
        let etc = Compressed::etc(format).filter(|_| self.etc);
        etc.or_else(|| Compressed::astc(format).filter(|_| self.astc))
    }
}

pub(crate) fn driver_features(physical: vk::PhysicalDevice) -> vk::PhysicalDeviceFeatures {
    let ask = loaded!(
        current(),
        c"vkGetPhysicalDeviceFeatures": vk::PFN_vkGetPhysicalDeviceFeatures
    );
    let mut features = vk::PhysicalDeviceFeatures::default();
    if let Some(ask) = ask {
        unsafe { ask(physical, &mut features) };
    }
    features
}

pub(crate) fn missing(physical: vk::PhysicalDevice) -> Missing {
    let mut known = KNOWN.lock();
    let known = known.get_or_insert_with(HashMap::new);
    *known.entry(physical.as_raw()).or_insert_with(|| {
        let features = driver_features(physical);
        let can_push = device_extensions(physical).iter().any(|known| {
            known
                .extension_name_as_c_str()
                .is_ok_and(|name| name == khr::push_descriptor::NAME)
        });
        let can_stand_in =
            can_push && features.shader_storage_image_write_without_format == vk::TRUE;
        let missing = Missing {
            etc: can_stand_in && features.texture_compression_etc2 == vk::FALSE,
            astc: can_stand_in && features.texture_compression_astc_ldr == vk::FALSE,
        };
        tracing::info!(?missing, "looked for textures of phones");
        missing
    })
}

pub(crate) fn is_any_missing() -> bool {
    let list = loaded!(
        current(),
        c"vkEnumeratePhysicalDevices": vk::PFN_vkEnumeratePhysicalDevices
    );
    let Some(list) = list.filter(|_| current() != vk::Instance::null()) else {
        return false;
    };
    let mut count = 0;
    unsafe {
        let _ = list(current(), &mut count, std::ptr::null_mut());
        let mut all = vec![vk::PhysicalDevice::null(); count as usize];
        let _ = list(current(), &mut count, all.as_mut_ptr());
        all.truncate(count as usize);
        all.into_iter().any(|physical| missing(physical).any())
    }
}

fn add_features(physical: vk::PhysicalDevice, features: &mut vk::PhysicalDeviceFeatures) {
    let missing = missing(physical);
    if missing.etc {
        features.texture_compression_etc2 = vk::TRUE;
    }
    if missing.astc {
        features.texture_compression_astc_ldr = vk::TRUE;
    }
}

pub(super) unsafe extern "system" fn features(
    physical: vk::PhysicalDevice,
    out: *mut vk::PhysicalDeviceFeatures,
) {
    let mut features = driver_features(physical);
    add_features(physical, &mut features);
    unsafe { out.write(features) };
}

pub(super) unsafe extern "system" fn features2(
    physical: vk::PhysicalDevice,
    out: *mut vk::PhysicalDeviceFeatures2<'_>,
) {
    let ask = loaded!(
        current(),
        c"vkGetPhysicalDeviceFeatures2": vk::PFN_vkGetPhysicalDeviceFeatures2
    );
    if let Some(ask) = ask {
        unsafe {
            ask(physical, out.cast());
            add_features(physical, &mut (*out).features);
        }
    }
}

pub(crate) struct WithoutTextures {
    plain: Option<Box<vk::PhysicalDeviceFeatures>>,
    changed: Option<(*mut vk::PhysicalDeviceFeatures, vk::PhysicalDeviceFeatures)>,
}

fn take_away(missing: Missing, features: &mut vk::PhysicalDeviceFeatures) {
    if missing.etc {
        features.texture_compression_etc2 = vk::FALSE;
    }
    if missing.astc {
        features.texture_compression_astc_ldr = vk::FALSE;
    }
}

impl WithoutTextures {
    pub(crate) unsafe fn of(missing: Missing, given: &vk::DeviceCreateInfo<'_>) -> Self {
        let plain = unsafe { given.p_enabled_features.as_ref() }.map(|features| {
            let mut features = Box::new(*features);
            take_away(missing, &mut features);
            features
        });
        let chained = unsafe {
            in_chain::<vk::PhysicalDeviceFeatures2<'_>>(
                given.p_next,
                vk::StructureType::PHYSICAL_DEVICE_FEATURES_2,
            )
        };
        let changed = chained.map(|chained| unsafe {
            let features = &raw mut (*chained.cast_mut()).features;
            let before = *features;
            take_away(missing, &mut *features);
            (features, before)
        });
        Self { plain, changed }
    }

    pub(crate) fn plain(&self) -> *const vk::PhysicalDeviceFeatures {
        self.plain
            .as_deref()
            .map_or(std::ptr::null(), std::ptr::from_ref)
    }
}

impl Drop for WithoutTextures {
    fn drop(&mut self) {
        if let Some((features, before)) = self.changed {
            unsafe { features.write(before) };
        }
    }
}

fn driver_format(physical: vk::PhysicalDevice, format: vk::Format) -> vk::FormatProperties {
    let ask = loaded!(
        current(),
        c"vkGetPhysicalDeviceFormatProperties": vk::PFN_vkGetPhysicalDeviceFormatProperties
    );
    let mut properties = vk::FormatProperties::default();
    if let Some(ask) = ask {
        unsafe { ask(physical, format, &mut properties) };
    }
    properties
}

fn stand_in_format(physical: vk::PhysicalDevice, stand_in: Compressed) -> vk::FormatProperties {
    vk::FormatProperties {
        optimal_tiling_features: driver_format(physical, stand_in.plain).optimal_tiling_features
            & POSSIBLE,
        ..vk::FormatProperties::default()
    }
}

pub(super) unsafe extern "system" fn format(
    physical: vk::PhysicalDevice,
    format: vk::Format,
    out: *mut vk::FormatProperties,
) {
    let properties = match missing(physical).stand_in(format) {
        Some(stand_in) => stand_in_format(physical, stand_in),
        None => driver_format(physical, format),
    };
    unsafe { out.write(properties) };
}

pub(super) unsafe extern "system" fn format2(
    physical: vk::PhysicalDevice,
    format: vk::Format,
    out: *mut vk::FormatProperties2<'_>,
) {
    let ask = loaded!(
        current(),
        c"vkGetPhysicalDeviceFormatProperties2": vk::PFN_vkGetPhysicalDeviceFormatProperties2
    );
    if let Some(ask) = ask {
        unsafe { ask(physical, format, out.cast()) };
    }
    let Some(stand_in) = missing(physical).stand_in(format) else {
        return;
    };
    let properties = stand_in_format(physical, stand_in);
    let out = unsafe { &mut *out };
    out.format_properties = properties;
    let wide = unsafe {
        in_chain::<vk::FormatProperties3<'_>>(out.p_next, vk::StructureType::FORMAT_PROPERTIES_3)
    };
    if let Some(wide) = wide {
        let features = u64::from(properties.optimal_tiling_features.as_raw());
        unsafe {
            (*wide.cast_mut()).optimal_tiling_features =
                vk::FormatFeatureFlags2::from_raw(features);
        }
    }
}

pub(crate) fn made_with(
    usage: vk::ImageUsageFlags,
    flags: vk::ImageCreateFlags,
) -> (vk::ImageUsageFlags, vk::ImageCreateFlags) {
    let flags = flags & !vk::ImageCreateFlags::BLOCK_TEXEL_VIEW_COMPATIBLE;
    (usage | MADE_WITH, flags | MADE_AS)
}

pub(super) unsafe extern "system" fn image_format(
    physical: vk::PhysicalDevice,
    format: vk::Format,
    kind: vk::ImageType,
    tiling: vk::ImageTiling,
    usage: vk::ImageUsageFlags,
    flags: vk::ImageCreateFlags,
    out: *mut vk::ImageFormatProperties,
) -> vk::Result {
    let ask = loaded!(
        current(),
        c"vkGetPhysicalDeviceImageFormatProperties": vk::PFN_vkGetPhysicalDeviceImageFormatProperties
    );
    let Some(ask) = ask else {
        return vk::Result::ERROR_FORMAT_NOT_SUPPORTED;
    };
    let Some(stand_in) = missing(physical).stand_in(format) else {
        return unsafe { ask(physical, format, kind, tiling, usage, flags, out) };
    };
    if kind != vk::ImageType::TYPE_2D || tiling != vk::ImageTiling::OPTIMAL {
        return vk::Result::ERROR_FORMAT_NOT_SUPPORTED;
    }
    let (usage, flags) = made_with(usage, flags);
    unsafe { ask(physical, stand_in.plain, kind, tiling, usage, flags, out) }
}

fn without_copies(families: &mut [vk::QueueFamilyProperties]) {
    let computes = vk::QueueFlags::COMPUTE | vk::QueueFlags::GRAPHICS;
    for family in families {
        let left = family.queue_flags & !vk::QueueFlags::TRANSFER;
        if !family.queue_flags.intersects(computes) && !left.is_empty() {
            family.queue_flags = left;
        }
    }
}

pub(super) unsafe extern "system" fn queues(
    physical: vk::PhysicalDevice,
    count: *mut u32,
    out: *mut vk::QueueFamilyProperties,
) {
    let ask = loaded!(
        current(),
        c"vkGetPhysicalDeviceQueueFamilyProperties": vk::PFN_vkGetPhysicalDeviceQueueFamilyProperties
    );
    let Some(ask) = ask else {
        return;
    };
    unsafe {
        ask(physical, count, out);
        if !out.is_null() && missing(physical).any() {
            without_copies(std::slice::from_raw_parts_mut(out, *count as usize));
        }
    }
}

pub(super) unsafe extern "system" fn queues2(
    physical: vk::PhysicalDevice,
    count: *mut u32,
    out: *mut vk::QueueFamilyProperties2<'_>,
) {
    let ask = loaded!(
        current(),
        c"vkGetPhysicalDeviceQueueFamilyProperties2":
            vk::PFN_vkGetPhysicalDeviceQueueFamilyProperties2
    );
    let Some(ask) = ask else {
        return;
    };
    unsafe {
        ask(physical, count, out.cast());
        if !out.is_null() && missing(physical).any() {
            for family in std::slice::from_raw_parts_mut(out, *count as usize) {
                without_copies(std::slice::from_mut(&mut family.queue_family_properties));
            }
        }
    }
}
