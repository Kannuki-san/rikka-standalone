use std::collections::HashMap;
use std::ffi::c_void;

use ash::vk::{self, Handle as _};
use rikka_nt_graphics::{ColorSpace, modifiers_of, screen};
use rikka_sync::Mutex;

use crate::chain::chained;
use crate::instance::{current, give, has, latest};
use crate::modern::{SurfaceCapabilitiesPresentId2, SurfaceCapabilitiesPresentWait2};

pub(crate) const LEAST_IMAGES: u32 = 3;
const MOST_IMAGES: u32 = 8;

#[derive(Clone, Copy, Debug)]
pub(crate) struct ShownFormat {
    pub(crate) format: vk::Format,
    pub(crate) drm: u32,
}

const XRGB8888: u32 = 0x3432_5258;
const XBGR8888: u32 = 0x3432_4258;
const XRGB2101010: u32 = 0x3033_5258;
const XBGR2101010: u32 = 0x3033_4258;
const XBGR16161616F: u32 = 0x4834_4258;

const FORMATS: [ShownFormat; 7] = [
    ShownFormat {
        format: vk::Format::B8G8R8A8_UNORM,
        drm: XRGB8888,
    },
    ShownFormat {
        format: vk::Format::B8G8R8A8_SRGB,
        drm: XRGB8888,
    },
    ShownFormat {
        format: vk::Format::R8G8B8A8_UNORM,
        drm: XBGR8888,
    },
    ShownFormat {
        format: vk::Format::R8G8B8A8_SRGB,
        drm: XBGR8888,
    },
    ShownFormat {
        format: vk::Format::A2B10G10R10_UNORM_PACK32,
        drm: XBGR2101010,
    },
    ShownFormat {
        format: vk::Format::A2R10G10B10_UNORM_PACK32,
        drm: XRGB2101010,
    },
    ShownFormat {
        format: vk::Format::R16G16B16A16_SFLOAT,
        drm: XBGR16161616F,
    },
];

const MODES: [vk::PresentModeKHR; 4] = [
    vk::PresentModeKHR::FIFO,
    vk::PresentModeKHR::FIFO_RELAXED,
    vk::PresentModeKHR::MAILBOX,
    vk::PresentModeKHR::IMMEDIATE,
];

#[derive(Debug, Default)]
struct Surfaces {
    windows: HashMap<vk::SurfaceKHR, u64>,
    last: u64,
}

static SURFACES: Mutex<Option<Surfaces>> = Mutex::new(None);

pub(crate) fn window_of(surface: vk::SurfaceKHR) -> Option<u64> {
    SURFACES.lock().as_ref()?.windows.get(&surface).copied()
}

pub(crate) fn extent_of(window: u64) -> Option<vk::Extent2D> {
    let size = screen()?.size(window)?;
    let [width, height] = if size.contains(&0) { [0; 2] } else { size };
    Some(vk::Extent2D { width, height })
}

type SurfaceInfo<'a> = vk::PhysicalDeviceSurfaceInfo2KHR<'a>;

pub(crate) unsafe extern "C" fn create(
    _instance: vk::Instance,
    asked: *const vk::Win32SurfaceCreateInfoKHR<'_>,
    _allocator: *const c_void,
    surface: *mut vk::SurfaceKHR,
) -> vk::Result {
    let window = unsafe { (*asked).hwnd } as u64;
    if extent_of(window).is_none() {
        return vk::Result::ERROR_OUT_OF_HOST_MEMORY;
    }
    let mut surfaces = SURFACES.lock();
    let surfaces = surfaces.get_or_insert_default();
    surfaces.last += 1;
    let made = vk::SurfaceKHR::from_raw(surfaces.last);
    surfaces.windows.insert(made, window);
    unsafe { *surface = made };
    vk::Result::SUCCESS
}

pub(crate) unsafe extern "C" fn destroy(
    _instance: vk::Instance,
    surface: vk::SurfaceKHR,
    _allocator: *const c_void,
) {
    if let Some(surfaces) = SURFACES.lock().as_mut() {
        surfaces.windows.remove(&surface);
    }
}

fn can_show(physical: vk::PhysicalDevice, family: u32) -> bool {
    const COMMANDS: vk::QueueFlags = vk::QueueFlags::from_raw(
        vk::QueueFlags::GRAPHICS.as_raw()
            | vk::QueueFlags::COMPUTE.as_raw()
            | vk::QueueFlags::TRANSFER.as_raw(),
    );
    let Some(instance) = current() else {
        return false;
    };
    let families = unsafe { instance.get_physical_device_queue_family_properties(physical) };
    families
        .get(family as usize)
        .is_some_and(|family| family.queue_flags.intersects(COMMANDS))
}

pub(crate) unsafe extern "C" fn is_shown(physical: vk::PhysicalDevice, family: u32) -> vk::Bool32 {
    can_show(physical, family).into()
}

pub(crate) unsafe extern "C" fn supports(
    physical: vk::PhysicalDevice,
    family: u32,
    _surface: vk::SurfaceKHR,
    is_supported: *mut vk::Bool32,
) -> vk::Result {
    unsafe { *is_supported = can_show(physical, family).into() };
    vk::Result::SUCCESS
}

pub(crate) fn modifiers_for(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    shown: ShownFormat,
    needed: vk::FormatFeatureFlags,
) -> Vec<u64> {
    let Some(screen) = screen() else {
        return Vec::new();
    };
    let wanted = screen.modifiers(shown.drm);
    let mut found = modifiers_of(instance, physical, shown.format, needed);
    found.retain(|modifier| wanted.contains(modifier));
    found
}

pub(crate) fn shown_format(format: vk::Format) -> Option<ShownFormat> {
    FORMATS.into_iter().find(|shown| shown.format == format)
}

const USUAL: vk::ImageUsageFlags = vk::ImageUsageFlags::from_raw(
    vk::ImageUsageFlags::COLOR_ATTACHMENT.as_raw()
        | vk::ImageUsageFlags::INPUT_ATTACHMENT.as_raw()
        | vk::ImageUsageFlags::SAMPLED.as_raw()
        | vk::ImageUsageFlags::TRANSFER_SRC.as_raw()
        | vk::ImageUsageFlags::TRANSFER_DST.as_raw(),
);

pub(crate) fn features_for(usage: vk::ImageUsageFlags) -> vk::FormatFeatureFlags {
    const PAIRS: [(vk::ImageUsageFlags, vk::FormatFeatureFlags); 5] = [
        (
            vk::ImageUsageFlags::COLOR_ATTACHMENT,
            vk::FormatFeatureFlags::COLOR_ATTACHMENT,
        ),
        (
            vk::ImageUsageFlags::SAMPLED,
            vk::FormatFeatureFlags::SAMPLED_IMAGE,
        ),
        (
            vk::ImageUsageFlags::TRANSFER_SRC,
            vk::FormatFeatureFlags::TRANSFER_SRC,
        ),
        (
            vk::ImageUsageFlags::TRANSFER_DST,
            vk::FormatFeatureFlags::TRANSFER_DST,
        ),
        (
            vk::ImageUsageFlags::STORAGE,
            vk::FormatFeatureFlags::STORAGE_IMAGE,
        ),
    ];
    PAIRS
        .into_iter()
        .filter(|(used, _)| usage.contains(*used))
        .fold(vk::FormatFeatureFlags::empty(), |all, (_, feature)| {
            all | feature
        })
}

fn describe(
    physical: vk::PhysicalDevice,
    surface: vk::SurfaceKHR,
) -> Option<vk::SurfaceCapabilitiesKHR> {
    let window = window_of(surface)?;
    let extent = extent_of(window)?;
    let instance = current()?;
    let stores = vk::ImageUsageFlags::STORAGE;
    let can_store =
        !modifiers_for(&instance, physical, FORMATS[0], features_for(stores)).is_empty();
    Some(vk::SurfaceCapabilitiesKHR {
        min_image_count: LEAST_IMAGES,
        max_image_count: MOST_IMAGES,
        current_extent: extent,
        min_image_extent: extent,
        max_image_extent: extent,
        max_image_array_layers: 1,
        supported_transforms: vk::SurfaceTransformFlagsKHR::IDENTITY,
        current_transform: vk::SurfaceTransformFlagsKHR::IDENTITY,
        supported_composite_alpha: vk::CompositeAlphaFlagsKHR::OPAQUE,
        supported_usage_flags: if can_store { USUAL | stores } else { USUAL },
    })
}

pub(crate) unsafe extern "C" fn capabilities(
    physical: vk::PhysicalDevice,
    surface: vk::SurfaceKHR,
    to: *mut vk::SurfaceCapabilitiesKHR,
) -> vk::Result {
    match describe(physical, surface) {
        Some(found) => {
            unsafe { *to = found };
            vk::Result::SUCCESS
        }
        None => vk::Result::ERROR_SURFACE_LOST_KHR,
    }
}

pub(crate) unsafe extern "C" fn more_capabilities(
    physical: vk::PhysicalDevice,
    asked: *const SurfaceInfo<'_>,
    to: *mut vk::SurfaceCapabilities2KHR<'_>,
) -> vk::Result {
    let to = unsafe { &mut *to };
    let Some(found) = describe(physical, unsafe { (*asked).surface }) else {
        return vk::Result::ERROR_SURFACE_LOST_KHR;
    };
    to.surface_capabilities = found;
    let next = to.p_next.cast_const();
    if let Some(exclusive) =
        unsafe { chained::<vk::SurfaceCapabilitiesFullScreenExclusiveEXT<'_>>(next) }
    {
        exclusive.full_screen_exclusive_supported = vk::TRUE;
    }
    if let Some(named) = unsafe { chained::<SurfaceCapabilitiesPresentId2>(next) } {
        named.is_supported = vk::TRUE;
    }
    if let Some(waited) = unsafe { chained::<SurfaceCapabilitiesPresentWait2>(next) } {
        waited.is_supported = vk::TRUE;
    }
    if let Some(quick) = unsafe { chained::<vk::LatencySurfaceCapabilitiesNV<'_>>(next) } {
        let count = &raw mut quick.present_mode_count;
        let _ = unsafe { give(&MODES, count, quick.p_present_modes) };
    }
    if let Some(protected) = unsafe { chained::<vk::SurfaceProtectedCapabilitiesKHR<'_>>(next) } {
        protected.supports_protected = vk::FALSE;
    }
    if let Some(scaling) = unsafe { chained::<vk::SurfacePresentScalingCapabilitiesEXT<'_>>(next) }
    {
        scaling.supported_present_scaling = vk::PresentScalingFlagsEXT::empty();
        scaling.supported_present_gravity_x = vk::PresentGravityFlagsEXT::empty();
        scaling.supported_present_gravity_y = vk::PresentGravityFlagsEXT::empty();
        scaling.min_scaled_image_extent = found.min_image_extent;
        scaling.max_scaled_image_extent = found.max_image_extent;
    }
    if let Some(compatible) = unsafe { chained::<vk::SurfacePresentModeCompatibilityEXT<'_>>(next) }
    {
        let count = &raw mut compatible.present_mode_count;
        return unsafe { give(&MODES, count, compatible.p_present_modes) };
    }
    vk::Result::SUCCESS
}

fn spaces_of(format: vk::Format) -> Vec<vk::ColorSpaceKHR> {
    let bright = match format {
        vk::Format::R16G16B16A16_SFLOAT => vk::ColorSpaceKHR::EXTENDED_SRGB_LINEAR_EXT,
        vk::Format::A2B10G10R10_UNORM_PACK32 | vk::Format::A2R10G10B10_UNORM_PACK32 => {
            vk::ColorSpaceKHR::HDR10_ST2084_EXT
        }
        _ => return vec![vk::ColorSpaceKHR::SRGB_NONLINEAR],
    };
    let is_there = has(latest(), ash::ext::swapchain_colorspace::NAME)
        && screen()
            .is_some_and(|screen| screen.light().is_high && screen.takes(color_space(bright)));
    let usual =
        (format != vk::Format::R16G16B16A16_SFLOAT).then_some(vk::ColorSpaceKHR::SRGB_NONLINEAR);
    { usual }
        .into_iter()
        .chain(is_there.then_some(bright))
        .collect()
}

pub(crate) fn color_space(space: vk::ColorSpaceKHR) -> ColorSpace {
    match space {
        vk::ColorSpaceKHR::EXTENDED_SRGB_LINEAR_EXT => ColorSpace::ScRgb,
        vk::ColorSpaceKHR::HDR10_ST2084_EXT => ColorSpace::Hdr10,
        _ => ColorSpace::Srgb,
    }
}

fn formats_of(physical: vk::PhysicalDevice) -> Vec<vk::SurfaceFormatKHR> {
    let Some(instance) = current() else {
        return Vec::new();
    };
    FORMATS
        .into_iter()
        .filter(|shown| !modifiers_for(&instance, physical, *shown, features_for(USUAL)).is_empty())
        .flat_map(|shown| {
            let spaces = spaces_of(shown.format).into_iter();
            spaces.map(move |color_space| vk::SurfaceFormatKHR {
                format: shown.format,
                color_space,
            })
        })
        .collect()
}

pub(crate) unsafe extern "C" fn formats(
    physical: vk::PhysicalDevice,
    _surface: vk::SurfaceKHR,
    count: *mut u32,
    to: *mut vk::SurfaceFormatKHR,
) -> vk::Result {
    unsafe { give(&formats_of(physical), count, to) }
}

pub(crate) unsafe extern "C" fn more_formats(
    physical: vk::PhysicalDevice,
    _asked: *const SurfaceInfo<'_>,
    count: *mut u32,
    to: *mut vk::SurfaceFormat2KHR<'_>,
) -> vk::Result {
    let all = formats_of(physical);
    if to.is_null() {
        return unsafe { give(&all, count, std::ptr::null_mut()) };
    }
    let count = unsafe { &mut *count };
    let given = all.len().min(*count as usize);
    for (index, format) in all[..given].iter().enumerate() {
        unsafe { (*to.add(index)).surface_format = *format };
    }
    *count = given as u32;
    if given < all.len() {
        vk::Result::INCOMPLETE
    } else {
        vk::Result::SUCCESS
    }
}

pub(crate) unsafe extern "C" fn modes(
    _physical: vk::PhysicalDevice,
    _surface: vk::SurfaceKHR,
    count: *mut u32,
    to: *mut vk::PresentModeKHR,
) -> vk::Result {
    unsafe { give(&MODES, count, to) }
}

pub(crate) unsafe extern "C" fn more_modes(
    _physical: vk::PhysicalDevice,
    _asked: *const SurfaceInfo<'_>,
    count: *mut u32,
    to: *mut vk::PresentModeKHR,
) -> vk::Result {
    unsafe { give(&MODES, count, to) }
}

pub(crate) unsafe extern "C" fn rectangles(
    _physical: vk::PhysicalDevice,
    surface: vk::SurfaceKHR,
    count: *mut u32,
    to: *mut vk::Rect2D,
) -> vk::Result {
    let Some(extent) = window_of(surface).and_then(extent_of) else {
        return vk::Result::ERROR_SURFACE_LOST_KHR;
    };
    let whole = vk::Rect2D {
        extent,
        ..vk::Rect2D::default()
    };
    unsafe { give(&[whole], count, to) }
}

pub(crate) unsafe extern "C" fn group_capabilities(
    _device: vk::Device,
    to: *mut vk::DeviceGroupPresentCapabilitiesKHR<'_>,
) -> vk::Result {
    let to = unsafe { &mut *to };
    to.present_mask = [0; vk::MAX_DEVICE_GROUP_SIZE];
    to.present_mask[0] = 1;
    to.modes = vk::DeviceGroupPresentModeFlagsKHR::LOCAL;
    vk::Result::SUCCESS
}

pub(crate) unsafe extern "C" fn group_modes(
    _device: vk::Device,
    _surface: vk::SurfaceKHR,
    to: *mut vk::DeviceGroupPresentModeFlagsKHR,
) -> vk::Result {
    unsafe { *to = vk::DeviceGroupPresentModeFlagsKHR::LOCAL };
    vk::Result::SUCCESS
}

pub(crate) unsafe extern "C" fn more_group_modes(
    _device: vk::Device,
    _asked: *const SurfaceInfo<'_>,
    to: *mut vk::DeviceGroupPresentModeFlagsKHR,
) -> vk::Result {
    unsafe { *to = vk::DeviceGroupPresentModeFlagsKHR::LOCAL };
    vk::Result::SUCCESS
}

pub(crate) unsafe extern "C" fn take_screen(
    _device: vk::Device,
    _swapchain: vk::SwapchainKHR,
) -> vk::Result {
    vk::Result::SUCCESS
}
