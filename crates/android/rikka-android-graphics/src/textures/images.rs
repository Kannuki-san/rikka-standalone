use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::Arc;

use ash::vk::{self, Handle as _};
use rikka_android_textures::{Compressed, Decoder, Support};
use rikka_sync::{Mutex, RwLock};

use super::physical::{Missing, made_with};
use super::{Image, Textures};
use crate::commands::loaded;
use crate::device::device;
use crate::images::in_chain;
use crate::instance::current;

impl Textures {
    pub(crate) fn new(
        physical: vk::PhysicalDevice,
        missing: Missing,
        fns: &ash::Device,
        push: ash::khr::push_descriptor::DeviceFn,
    ) -> Option<Self> {
        if missing == Missing::default() {
            return None;
        }
        let memory = loaded!(
            current(),
            c"vkGetPhysicalDeviceMemoryProperties": vk::PFN_vkGetPhysicalDeviceMemoryProperties
        )?;
        let about = loaded!(
            current(),
            c"vkGetPhysicalDeviceProperties": vk::PFN_vkGetPhysicalDeviceProperties
        )?;
        let mut properties = vk::PhysicalDeviceProperties::default();
        let mut support = Support {
            memory: vk::PhysicalDeviceMemoryProperties::default(),
            storage_alignment: 0,
            uniform_alignment: 0,
        };
        unsafe {
            memory(physical, &mut support.memory);
            about(physical, &mut properties);
        }
        support.storage_alignment = properties.limits.min_storage_buffer_offset_alignment;
        support.uniform_alignment = properties.limits.min_uniform_buffer_offset_alignment;
        let decoder = unsafe { Decoder::new(fns, &support) }
            .inspect_err(|error| tracing::error!(%error, "failed to prepare textures of phones"));
        Some(Self {
            decoder: decoder.ok()?,
            push,
            missing,
            images: RwLock::new(HashMap::new()),
        })
    }

    pub(crate) fn stand_in(&self, format: vk::Format) -> Option<Compressed> {
        self.missing.stand_in(format)
    }

    pub(super) fn image(&self, image: vk::Image) -> Option<Arc<Image>> {
        self.images.read().get(&image.as_raw()).cloned()
    }

    pub(super) fn decoder(&self) -> (&Decoder, &ash::khr::push_descriptor::DeviceFn) {
        (&self.decoder, &self.push)
    }

    pub(crate) unsafe fn create(
        &self,
        fns: &ash::Device,
        given: &vk::ImageCreateInfo<'_>,
        format: Compressed,
    ) -> Result<vk::Image, vk::Result> {
        let image = unsafe { with_stand_in(given, format, |given| fns.create_image(given, None)) }?;
        let known = Image {
            format,
            usage: given.usage,
            views: Mutex::default(),
        };
        self.images.write().insert(image.as_raw(), Arc::new(known));
        Ok(image)
    }

    pub(crate) unsafe fn forget(&self, fns: &ash::Device, image: vk::Image) {
        let Some(known) = self.images.write().remove(&image.as_raw()) else {
            return;
        };
        for (_, view) in known.views.lock().drain() {
            unsafe { fns.destroy_image_view(view, None) };
        }
    }

    pub(crate) unsafe fn destroy(&self, fns: &ash::Device) {
        let images: Vec<_> = self.images.read().keys().copied().collect();
        for image in images {
            unsafe { self.forget(fns, vk::Image::from_raw(image)) };
        }
        unsafe { self.decoder.destroy(fns) };
    }
}

impl Image {
    pub(super) fn view(
        &self,
        fns: &ash::Device,
        image: vk::Image,
        level: u32,
    ) -> Result<vk::ImageView, vk::Result> {
        let mut views = self.views.lock();
        if let Some(view) = views.get(&level) {
            return Ok(*view);
        }
        let view = unsafe { Decoder::view(fns, image, self.format, level) }?;
        views.insert(level, view);
        Ok(view)
    }
}

unsafe fn with_stand_in<T>(
    given: &vk::ImageCreateInfo<'_>,
    format: Compressed,
    act: impl FnOnce(&vk::ImageCreateInfo<'_>) -> T,
) -> T {
    let (usage, flags) = made_with(given.usage, given.flags);
    let formats = unsafe {
        in_chain::<vk::ImageFormatListCreateInfo<'_>>(
            given.p_next,
            vk::StructureType::IMAGE_FORMAT_LIST_CREATE_INFO,
        )
    };
    let hidden = formats.map(|formats| unsafe {
        let count = &raw mut (*formats.cast_mut()).view_format_count;
        (count, count.replace(0))
    });
    let result = act(&vk::ImageCreateInfo {
        format: format.plain,
        usage,
        flags,
        ..*given
    });
    if let Some((count, before)) = hidden {
        unsafe { count.write(before) };
    }
    result
}

pub(super) unsafe extern "system" fn view(
    handle: vk::Device,
    information: *const vk::ImageViewCreateInfo<'_>,
    _: *const c_void,
    out: *mut vk::ImageView,
) -> vk::Result {
    let Some(device) = device(handle) else {
        return vk::Result::ERROR_DEVICE_LOST;
    };
    let given = unsafe { &*information };
    let make = |information: &vk::ImageViewCreateInfo<'_>| unsafe {
        (device.fns.fp_v1_0().create_image_view)(handle, information, std::ptr::null(), out)
    };
    let textures = device.textures.as_ref();
    let known = textures.and_then(|textures| Some((textures, textures.image(given.image)?)));
    let Some((textures, image)) = known else {
        return make(given);
    };
    let Some(format) = textures.stand_in(given.format) else {
        return vk::Result::ERROR_FORMAT_NOT_SUPPORTED;
    };
    let limits_usage = unsafe {
        in_chain::<vk::ImageViewUsageCreateInfo<'_>>(
            given.p_next,
            vk::StructureType::IMAGE_VIEW_USAGE_CREATE_INFO,
        )
    }
    .is_some();
    let usage = vk::ImageViewUsageCreateInfo {
        p_next: given.p_next,
        ..vk::ImageViewUsageCreateInfo::default().usage(image.usage)
    };
    make(&vk::ImageViewCreateInfo {
        p_next: match limits_usage {
            true => given.p_next,
            false => (&raw const usage).cast(),
        },
        format: format.plain,
        ..*given
    })
}

pub(super) unsafe extern "system" fn image_needs(
    handle: vk::Device,
    information: *const vk::DeviceImageMemoryRequirements<'_>,
    out: *mut vk::MemoryRequirements2<'_>,
) {
    let Some(device) = device(handle) else {
        return;
    };
    let given = unsafe { &*information };
    let ask = |information: &vk::DeviceImageMemoryRequirements<'_>| unsafe {
        (device.fns.fp_v1_3().get_device_image_memory_requirements)(
            handle,
            information,
            out.cast(),
        );
    };
    let image = unsafe { &*given.p_create_info };
    let textures = device.textures.as_ref();
    match textures.and_then(|textures| textures.stand_in(image.format)) {
        Some(format) => unsafe {
            with_stand_in(image, format, |image| {
                ask(&vk::DeviceImageMemoryRequirements {
                    p_create_info: image,
                    ..*given
                });
            });
        },
        None => ask(given),
    }
}

unsafe fn with_readable<T>(
    given: &vk::BufferCreateInfo<'_>,
    act: impl FnOnce(&vk::BufferCreateInfo<'_>) -> T,
) -> T {
    let readable =
        |usage: vk::BufferUsageFlags| match usage.contains(vk::BufferUsageFlags::TRANSFER_SRC) {
            true => usage | vk::BufferUsageFlags::STORAGE_BUFFER,
            false => usage,
        };
    const WIDE_USAGE: vk::StructureType = vk::StructureType::from_raw(1_000_470_006);
    let wide = unsafe { in_chain::<WideUsage>(given.p_next, WIDE_USAGE) };
    let changed = wide.map(|wide| unsafe {
        let usage = &raw mut (*wide.cast_mut()).usage;
        let before = *usage;
        let low = readable(vk::BufferUsageFlags::from_raw(before as u32));
        usage.write(before | u64::from(low.as_raw()));
        (usage, before)
    });
    let result = act(&vk::BufferCreateInfo {
        usage: readable(given.usage),
        ..*given
    });
    if let Some((usage, before)) = changed {
        unsafe { usage.write(before) };
    }
    result
}

#[repr(C)]
struct WideUsage {
    kind: vk::StructureType,
    next: *const c_void,
    usage: u64,
}

pub(super) unsafe extern "system" fn buffer(
    handle: vk::Device,
    information: *const vk::BufferCreateInfo<'_>,
    _: *const c_void,
    out: *mut vk::Buffer,
) -> vk::Result {
    let Some(device) = device(handle) else {
        return vk::Result::ERROR_DEVICE_LOST;
    };
    let make = |information: &vk::BufferCreateInfo<'_>| unsafe {
        (device.fns.fp_v1_0().create_buffer)(handle, information, std::ptr::null(), out)
    };
    let given = unsafe { &*information };
    match device.textures {
        Some(_) => unsafe { with_readable(given, make) },
        None => make(given),
    }
}

pub(super) unsafe extern "system" fn buffer_needs(
    handle: vk::Device,
    information: *const vk::DeviceBufferMemoryRequirements<'_>,
    out: *mut vk::MemoryRequirements2<'_>,
) {
    let Some(device) = device(handle) else {
        return;
    };
    let given = unsafe { &*information };
    let ask = |information: &vk::DeviceBufferMemoryRequirements<'_>| unsafe {
        (device.fns.fp_v1_3().get_device_buffer_memory_requirements)(
            handle,
            information,
            out.cast(),
        );
    };
    match device.textures {
        Some(_) => unsafe {
            with_readable(&*given.p_create_info, |buffer| {
                ask(&vk::DeviceBufferMemoryRequirements {
                    p_create_info: buffer,
                    ..*given
                });
            });
        },
        None => ask(given),
    }
}
