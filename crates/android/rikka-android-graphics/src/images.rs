use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::OnceLock;

use ash::vk::{self, Handle as _};
use rikka_android_cpu::call_guest;
use rikka_android_gralloc::{Description, PixelFormat};
use rikka_sync::Mutex;

use crate::commands::loaded;
use crate::device::{Device, device};
use crate::handle::Handle;
use crate::instance::current;
use crate::notes::Notes;
use crate::split::{self, Coding};
use crate::textures::{self, made_with, missing};

const NATIVE_BUFFER: vk::StructureType = vk::StructureType::from_raw(1_000_010_000);
const RENDER_TARGET: u64 = 1 << 9;
const TEXTURE: u64 = 1 << 8;
const GRAPHIC_USAGE: u64 = RENDER_TARGET | TEXTURE;
const NATIVE_LIBRARY: &str = "/system/lib64/libnativewindow.so";
const REMEMBERED: usize = 32;

#[repr(C)]
struct NativeBuffer {
    kind: vk::StructureType,
    next: *const c_void,
    handle: *const Handle,
}

#[repr(C)]
struct Link {
    kind: vk::StructureType,
    next: *const Link,
}

pub(crate) unsafe fn in_chain<T>(
    chain: *const c_void,
    kind: vk::StructureType,
) -> Option<*const T> {
    let mut link = chain.cast::<Link>();
    while let Some(known) = unsafe { link.as_ref() } {
        if known.kind == kind {
            return Some(link.cast());
        }
        link = known.next;
    }
    None
}

static OWNED: Mutex<Option<HashMap<u64, vk::DeviceMemory>>> = Mutex::new(None);
static ASKED: Mutex<Vec<Description>> = Mutex::new(Vec::new());

fn planes(description: &Description) -> Vec<vk::SubresourceLayout> {
    let mut planes = description.planes;
    if PixelFormat(description.format) == PixelFormat::YV12 {
        planes.swap(1, 2);
    }
    planes[..description.plane_count as usize]
        .iter()
        .map(|(offset, stride)| vk::SubresourceLayout {
            offset: u64::from(*offset),
            row_pitch: u64::from(*stride),
            ..vk::SubresourceLayout::default()
        })
        .collect()
}

unsafe fn create_for(
    device: &Device,
    given: &vk::ImageCreateInfo<'_>,
    description: &Description,
) -> Result<vk::Image, vk::Result> {
    let planes = planes(description);
    let mut formats = unsafe {
        in_chain::<vk::ImageFormatListCreateInfo<'_>>(
            given.p_next,
            vk::StructureType::IMAGE_FORMAT_LIST_CREATE_INFO,
        )
    }
    .map(|formats| vk::ImageFormatListCreateInfo {
        p_next: std::ptr::null(),
        ..unsafe { *formats }
    });
    let mut memory = vk::ExternalMemoryImageCreateInfo::default()
        .handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
    let mut layout = vk::ImageDrmFormatModifierExplicitCreateInfoEXT::default()
        .drm_format_modifier(description.modifier)
        .plane_layouts(&planes);
    let format = match given.format {
        vk::Format::UNDEFINED => format_of(description),
        format => format,
    };
    let mut information = vk::ImageCreateInfo {
        p_next: std::ptr::null(),
        tiling: vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT,
        initial_layout: vk::ImageLayout::UNDEFINED,
        format,
        ..*given
    }
    .push_next(&mut memory)
    .push_next(&mut layout);
    if let Some(formats) = &mut formats {
        information = information.push_next(formats);
    }
    unsafe { device.fns.create_image(&information, None) }
}

fn format_of(description: &Description) -> vk::Format {
    match PixelFormat(description.format) {
        PixelFormat::RGB_565 => vk::Format::R5G6B5_UNORM_PACK16,
        PixelFormat::BGRA_8888 => vk::Format::B8G8R8A8_UNORM,
        PixelFormat::RGBA_FP16 => vk::Format::R16G16B16A16_SFLOAT,
        PixelFormat::RGBA_1010102 => vk::Format::A2B10G10R10_UNORM_PACK32,
        PixelFormat::YCBCR_420_888 => vk::Format::G8_B8R8_2PLANE_420_UNORM,
        PixelFormat::YCBCR_P010 => vk::Format::G10X6_B10X6R10X6_2PLANE_420_UNORM_3PACK16,
        PixelFormat::YV12 => vk::Format::G8_B8_R8_3PLANE_420_UNORM,
        PixelFormat::R_8 => vk::Format::R8_UNORM,
        _ => vk::Format::R8G8B8A8_UNORM,
    }
}

fn memory_kinds(device: &Device, file: i32) -> u32 {
    let mut properties = vk::MemoryFdPropertiesKHR::default();
    let result = unsafe {
        (device.memory_fd.get_memory_fd_properties_khr)(
            device.handle,
            vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT,
            file,
            &mut properties,
        )
    };
    match result {
        vk::Result::SUCCESS => properties.memory_type_bits,
        _ => 0,
    }
}

unsafe fn import(
    device: &Device,
    image: vk::Image,
    handle: &Handle,
) -> Result<vk::DeviceMemory, vk::Result> {
    let fns = &device.fns;
    let needs = unsafe { fns.get_image_memory_requirements(image) };
    let kinds = needs.memory_type_bits & memory_kinds(device, handle.files[0]);
    if kinds == 0 {
        return Err(vk::Result::ERROR_INVALID_EXTERNAL_HANDLE);
    }
    let file = unsafe { libc::fcntl(handle.files[0], libc::F_DUPFD_CLOEXEC, 0) };
    let mut import = vk::ImportMemoryFdInfoKHR::default()
        .handle_type(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT)
        .fd(file);
    let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().image(image);
    let information = vk::MemoryAllocateInfo::default()
        .allocation_size(needs.size)
        .memory_type_index(kinds.trailing_zeros())
        .push_next(&mut import)
        .push_next(&mut dedicated);
    let memory = unsafe { fns.allocate_memory(&information, None) }.inspect_err(|_| {
        unsafe { libc::close(file) };
    })?;
    unsafe { fns.bind_image_memory(image, memory, 0) }
        .inspect_err(|_| unsafe { fns.free_memory(memory, None) })?;
    Ok(memory)
}

unsafe fn create_for_window(
    device: &Device,
    given: &vk::ImageCreateInfo<'_>,
    buffer: *const NativeBuffer,
) -> Result<vk::Image, vk::Result> {
    let invalid = vk::Result::ERROR_INVALID_EXTERNAL_HANDLE;
    let handle = unsafe { Handle::at((*buffer).handle) }.ok_or(invalid)?;
    let description = handle.description().ok_or(invalid)?;
    let image = unsafe { create_for(device, given, &description) }?;
    let memory = unsafe { import(device, image, handle) }
        .inspect_err(|_| unsafe { device.fns.destroy_image(image, None) })?;
    let mut owned = OWNED.lock();
    owned
        .get_or_insert_with(HashMap::new)
        .insert(image.as_raw(), memory);
    Ok(image)
}

fn is_for_hardware_buffer(given: &vk::ImageCreateInfo<'_>) -> bool {
    let external = unsafe {
        in_chain::<vk::ExternalMemoryImageCreateInfo<'_>>(
            given.p_next,
            vk::StructureType::EXTERNAL_MEMORY_IMAGE_CREATE_INFO,
        )
    };
    external.is_some_and(|external| {
        let kinds = unsafe { (*external).handle_types };
        kinds.contains(vk::ExternalMemoryHandleTypeFlags::ANDROID_HARDWARE_BUFFER_ANDROID)
    })
}

pub(crate) unsafe extern "system" fn create(
    handle: vk::Device,
    information: *const vk::ImageCreateInfo<'_>,
    _: *const c_void,
    out: *mut vk::Image,
) -> vk::Result {
    let Some(device) = device(handle) else {
        return vk::Result::ERROR_DEVICE_LOST;
    };
    let given = unsafe { &*information };
    let made = if let Some(buffer) = unsafe { in_chain(given.p_next, NATIVE_BUFFER) } {
        unsafe { create_for_window(&device, given, buffer) }
    } else if unsafe {
        in_chain::<Link>(
            given.p_next,
            vk::StructureType::IMAGE_SWAPCHAIN_CREATE_INFO_KHR,
        )
    }
    .is_some()
    {
        Err(vk::Result::ERROR_FEATURE_NOT_PRESENT)
    } else if is_for_hardware_buffer(given) {
        let known =
            ASKED.lock().iter().rev().copied().find(|known| {
                (known.width, known.height) == (given.extent.width, given.extent.height)
            });
        match known {
            Some(description) => {
                let made = unsafe { create_for(&device, given, &description) };
                if let (Ok(image), vk::Format::UNDEFINED) = (made, given.format) {
                    split::remember(image, format_of(&description));
                }
                made
            }
            None => Err(vk::Result::ERROR_FORMAT_NOT_SUPPORTED),
        }
    } else {
        let textures = device.textures.as_ref();
        let stand_in =
            textures.and_then(|textures| Some((textures, textures.stand_in(given.format)?)));
        match stand_in {
            Some((textures, format)) => unsafe { textures.create(&device.fns, given, format) },
            None => unsafe { device.fns.create_image(given, None) },
        }
    };
    match made {
        Ok(image) => {
            unsafe { out.write(image) };
            vk::Result::SUCCESS
        }
        Err(error) => {
            tracing::warn!(%error, width = given.extent.width, "failed to create image");
            error
        }
    }
}

pub(crate) unsafe extern "system" fn destroy(
    handle: vk::Device,
    image: vk::Image,
    _: *const c_void,
) {
    let Some(device) = device(handle) else {
        return;
    };
    if let Some(textures) = &device.textures {
        unsafe { textures.forget(&device.fns, image) };
    }
    split::forget(image);
    unsafe { device.fns.destroy_image(image, None) };
    let memory = OWNED
        .lock()
        .as_mut()
        .and_then(|owned| owned.remove(&image.as_raw()));
    if let Some(memory) = memory {
        unsafe { device.fns.free_memory(memory, None) };
    }
}

pub(crate) unsafe extern "system" fn view(
    handle: vk::Device,
    information: *const vk::ImageViewCreateInfo<'_>,
    _: *const c_void,
    out: *mut vk::ImageView,
) -> vk::Result {
    let Some(device) = device(handle) else {
        return vk::Result::ERROR_DEVICE_LOST;
    };
    let given = unsafe { &*information };
    let format = match given.format {
        vk::Format::UNDEFINED => split::format(given.image).unwrap_or_default(),
        format => format,
    };
    unsafe { textures::view(&device, &vk::ImageViewCreateInfo { format, ..*given }, out) }
}

unsafe fn native_handle<'a>(buffer: *const c_void) -> Option<&'a Handle> {
    static FIND: OnceLock<Option<u64>> = OnceLock::new();
    let find = FIND.get_or_init(|| {
        rikka_android_cpu::guest_symbol(NATIVE_LIBRARY, "AHardwareBuffer_getNativeHandle")
    });
    let address = unsafe { call_guest((*find)?, [buffer as u64, 0, 0, 0, 0, 0]) };
    unsafe { Handle::at(address as *const Handle) }
}

pub(crate) unsafe extern "system" fn buffer_properties(
    handle: vk::Device,
    buffer: *const c_void,
    out: *mut vk::AndroidHardwareBufferPropertiesANDROID<'_>,
) -> vk::Result {
    let invalid = vk::Result::ERROR_INVALID_EXTERNAL_HANDLE;
    let Some(device) = device(handle) else {
        return vk::Result::ERROR_DEVICE_LOST;
    };
    let native = unsafe { native_handle(buffer) };
    let Some((native, description)) =
        native.and_then(|native| Some((native, native.description()?)))
    else {
        return invalid;
    };
    {
        let mut asked = ASKED.lock();
        asked.retain(|known| known.identity != description.identity);
        if asked.len() == REMEMBERED {
            asked.remove(0);
        }
        asked.push(description);
    }
    let out = unsafe { &mut *out };
    out.allocation_size = description.len;
    out.memory_type_bits = memory_kinds(&device, native.files[0]);
    let formats = unsafe {
        in_chain::<vk::AndroidHardwareBufferFormatPropertiesANDROID<'_>>(
            out.p_next,
            vk::StructureType::ANDROID_HARDWARE_BUFFER_FORMAT_PROPERTIES_ANDROID,
        )
    };
    if let Some(formats) = formats {
        let formats = unsafe { &mut *formats.cast_mut() };
        let format = format_of(&description);
        let is_split = PixelFormat(description.format).is_split();
        formats.format = if is_split {
            vk::Format::UNDEFINED
        } else {
            format
        };
        formats.external_format = format.as_raw() as u64;
        formats.format_features = vk::FormatFeatureFlags::SAMPLED_IMAGE
            | vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR
            | vk::FormatFeatureFlags::TRANSFER_SRC
            | vk::FormatFeatureFlags::TRANSFER_DST
            | match is_split {
                true => {
                    vk::FormatFeatureFlags::MIDPOINT_CHROMA_SAMPLES
                        | vk::FormatFeatureFlags::SAMPLED_IMAGE_YCBCR_CONVERSION_LINEAR_FILTER
                }
                false => {
                    vk::FormatFeatureFlags::COLOR_ATTACHMENT
                        | vk::FormatFeatureFlags::COLOR_ATTACHMENT_BLEND
                }
            };
        formats.sampler_ycbcr_conversion_components = vk::ComponentMapping::default();
        let coding = is_split.then(|| {
            let notes = Notes::map(native.files[1]);
            Coding::of(&description, notes.map_or(0, |notes| notes.dataspace()))
        });
        let coding = coding.unwrap_or(Coding {
            model: vk::SamplerYcbcrModelConversion::RGB_IDENTITY,
            range: vk::SamplerYcbcrRange::ITU_FULL,
        });
        formats.suggested_ycbcr_model = coding.model;
        formats.suggested_ycbcr_range = coding.range;
        formats.suggested_x_chroma_offset = vk::ChromaLocation::MIDPOINT;
        formats.suggested_y_chroma_offset = vk::ChromaLocation::MIDPOINT;
    }
    vk::Result::SUCCESS
}

pub(crate) unsafe extern "system" fn allocate(
    handle: vk::Device,
    information: *const vk::MemoryAllocateInfo<'_>,
    _: *const c_void,
    out: *mut vk::DeviceMemory,
) -> vk::Result {
    let Some(device) = device(handle) else {
        return vk::Result::ERROR_DEVICE_LOST;
    };
    let given = unsafe { &*information };
    let import = unsafe {
        in_chain::<vk::ImportAndroidHardwareBufferInfoANDROID<'_>>(
            given.p_next,
            vk::StructureType::IMPORT_ANDROID_HARDWARE_BUFFER_INFO_ANDROID,
        )
    };
    let Some(import) = import else {
        return unsafe {
            (device.fns.fp_v1_0().allocate_memory)(handle, given, std::ptr::null(), out)
        };
    };
    let Some(native) = (unsafe { native_handle((*import).buffer.cast()) }) else {
        return vk::Result::ERROR_INVALID_EXTERNAL_HANDLE;
    };
    let dedicated = unsafe {
        in_chain::<vk::MemoryDedicatedAllocateInfo<'_>>(
            given.p_next,
            vk::StructureType::MEMORY_DEDICATED_ALLOCATE_INFO,
        )
    };
    let mut dedicated = dedicated.map(|dedicated| vk::MemoryDedicatedAllocateInfo {
        p_next: std::ptr::null(),
        ..unsafe { *dedicated }
    });
    let size = match &dedicated {
        Some(dedicated) if dedicated.image != vk::Image::null() => {
            unsafe { device.fns.get_image_memory_requirements(dedicated.image) }.size
        }
        _ => given.allocation_size,
    };
    let file = unsafe { libc::fcntl(native.files[0], libc::F_DUPFD_CLOEXEC, 0) };
    let mut import = vk::ImportMemoryFdInfoKHR::default()
        .handle_type(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT)
        .fd(file);
    let mut wanted = vk::MemoryAllocateInfo::default()
        .allocation_size(size)
        .memory_type_index(given.memory_type_index)
        .push_next(&mut import);
    if let Some(dedicated) = &mut dedicated {
        wanted = wanted.push_next(dedicated);
    }
    let result =
        unsafe { (device.fns.fp_v1_0().allocate_memory)(handle, &wanted, std::ptr::null(), out) };
    if result != vk::Result::SUCCESS {
        unsafe { libc::close(file) };
        tracing::warn!(error = %result, size, "failed to import memory");
    }
    result
}

pub(crate) unsafe extern "system" fn export(
    _: vk::Device,
    _: *const c_void,
    _: *mut *mut c_void,
) -> vk::Result {
    vk::Result::ERROR_FEATURE_NOT_PRESENT
}

pub(crate) unsafe extern "system" fn format_properties(
    physical: vk::PhysicalDevice,
    information: *const vk::PhysicalDeviceImageFormatInfo2<'_>,
    out: *mut vk::ImageFormatProperties2<'_>,
) -> vk::Result {
    let ask = loaded!(
        current(),
        c"vkGetPhysicalDeviceImageFormatProperties2": vk::PFN_vkGetPhysicalDeviceImageFormatProperties2
    );
    let Some(ask) = ask else {
        return vk::Result::ERROR_FORMAT_NOT_SUPPORTED;
    };
    let given = unsafe { &*information };
    let external = unsafe {
        in_chain::<vk::PhysicalDeviceExternalImageFormatInfo<'_>>(
            given.p_next,
            vk::StructureType::PHYSICAL_DEVICE_EXTERNAL_IMAGE_FORMAT_INFO,
        )
    };
    let kind = vk::ExternalMemoryHandleTypeFlags::ANDROID_HARDWARE_BUFFER_ANDROID;
    if !external.is_some_and(|external| unsafe { (*external).handle_type } == kind) {
        let Some(format) = missing(physical).stand_in(given.format) else {
            return unsafe { ask(physical, given, out) };
        };
        if given.ty != vk::ImageType::TYPE_2D || given.tiling != vk::ImageTiling::OPTIMAL {
            return vk::Result::ERROR_FORMAT_NOT_SUPPORTED;
        }
        let (usage, flags) = made_with(given.usage, given.flags);
        let stand_in = vk::PhysicalDeviceImageFormatInfo2 {
            format: format.plain,
            usage,
            flags,
            ..*given
        };
        return unsafe { ask(physical, &stand_in, out) };
    }
    let plain = vk::PhysicalDeviceImageFormatInfo2 {
        p_next: std::ptr::null(),
        ..*given
    };
    let mut answer = vk::ImageFormatProperties2::default();
    let result = unsafe { ask(physical, &plain, &mut answer) };
    let out = unsafe { &mut *out };
    out.image_format_properties = answer.image_format_properties;
    if let Some(properties) = unsafe {
        in_chain::<vk::ExternalImageFormatProperties<'_>>(
            out.p_next,
            vk::StructureType::EXTERNAL_IMAGE_FORMAT_PROPERTIES,
        )
    } {
        let properties = unsafe { &mut *properties.cast_mut() };
        properties.external_memory_properties = vk::ExternalMemoryProperties {
            external_memory_features: vk::ExternalMemoryFeatureFlags::IMPORTABLE
                | vk::ExternalMemoryFeatureFlags::DEDICATED_ONLY,
            export_from_imported_handle_types: kind,
            compatible_handle_types: kind,
        };
    }
    if let Some(usage) = unsafe {
        in_chain::<vk::AndroidHardwareBufferUsageANDROID<'_>>(
            out.p_next,
            vk::StructureType::ANDROID_HARDWARE_BUFFER_USAGE_ANDROID,
        )
    } {
        unsafe { (*usage.cast_mut()).android_hardware_buffer_usage = GRAPHIC_USAGE };
    }
    result
}

pub(crate) unsafe extern "system" fn usage(
    _: vk::Device,
    _: vk::Format,
    _: vk::ImageUsageFlags,
    out: *mut i32,
) -> vk::Result {
    unsafe { out.write(GRAPHIC_USAGE as i32) };
    vk::Result::SUCCESS
}

pub(crate) unsafe extern "system" fn usage2(
    _: vk::Device,
    _: vk::Format,
    _: vk::ImageUsageFlags,
    _: u32,
    consumer: *mut u64,
    producer: *mut u64,
) -> vk::Result {
    unsafe {
        consumer.write(TEXTURE);
        producer.write(RENDER_TARGET);
    }
    vk::Result::SUCCESS
}

pub(crate) unsafe extern "system" fn usage3(
    _: vk::Device,
    _: *const c_void,
    out: *mut u64,
) -> vk::Result {
    unsafe { out.write(GRAPHIC_USAGE) };
    vk::Result::SUCCESS
}
