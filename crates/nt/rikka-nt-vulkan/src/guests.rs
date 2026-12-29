use std::os::fd::{AsFd as _, AsRawFd as _, IntoRawFd as _};

use rikka_vulkan::vk;

use crate::chain::chained;
use crate::device::{Device, known};
use crate::instance::result;
use crate::swapchain::{Place, find};

const OF_DISPLAY: vk::ExternalMemoryHandleTypeFlags =
    vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT;

pub(crate) fn create(
    device: &Device,
    asked: &vk::ImageCreateInfo<'_>,
    swapchain: vk::SwapchainKHR,
) -> Result<vk::Image, vk::Result> {
    let Place { picture, wanted } = find(swapchain)
        .and_then(|swapchain| swapchain.place(0))
        .ok_or(vk::Result::ERROR_SURFACE_LOST_KHR)?;
    let planes: Vec<_> = picture
        .planes
        .iter()
        .map(|(offset, stride)| vk::SubresourceLayout {
            offset: u64::from(*offset),
            row_pitch: u64::from(*stride),
            ..vk::SubresourceLayout::default()
        })
        .collect();
    let mut external = vk::ExternalMemoryImageCreateInfo::default().handle_types(OF_DISPLAY);
    let mut layout = vk::ImageDrmFormatModifierExplicitCreateInfoEXT::default()
        .drm_format_modifier(picture.modifier)
        .plane_layouts(&planes);
    let mut formats = vk::ImageFormatListCreateInfo::default().view_formats(&wanted.view_formats);
    let mut information = vk::ImageCreateInfo::default()
        .flags(wanted.flags | (asked.flags & vk::ImageCreateFlags::ALIAS))
        .image_type(asked.image_type)
        .format(asked.format)
        .extent(asked.extent)
        .mip_levels(asked.mip_levels)
        .array_layers(asked.array_layers)
        .samples(asked.samples)
        .tiling(vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT)
        .usage(wanted.usage)
        .push_next(&mut external)
        .push_next(&mut layout);
    if !wanted.view_formats.is_empty() {
        information = information.push_next(&mut formats);
    }
    unsafe { device.raw.create_image(&information) }
}

fn bind_to(device: &Device, image: vk::Image, place: &Place) -> Result<(), vk::Result> {
    let file = place
        .picture
        .memory
        .as_fd()
        .try_clone_to_owned()
        .map_err(|_| vk::Result::ERROR_OUT_OF_HOST_MEMORY)?;
    let mut found = vk::MemoryFdPropertiesKHR::default();
    let raw = &device.raw;
    unsafe {
        raw.get_memory_fd_properties(OF_DISPLAY, file.as_raw_fd(), &mut found)?;
    }
    let requirements = unsafe { raw.get_image_memory_requirements(image) };
    let kinds = requirements.memory_type_bits & found.memory_type_bits;
    if kinds == 0 {
        return Err(vk::Result::ERROR_INVALID_EXTERNAL_HANDLE);
    }
    let mut import = vk::ImportMemoryFdInfoKHR::default()
        .handle_type(OF_DISPLAY)
        .fd(file.as_raw_fd());
    let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().image(image);
    let allocation = vk::MemoryAllocateInfo::default()
        .allocation_size(requirements.size)
        .memory_type_index(kinds.trailing_zeros())
        .push_next(&mut import)
        .push_next(&mut dedicated);
    let memory = unsafe { raw.allocate_memory(&allocation)? };
    let _ = file.into_raw_fd();
    unsafe { raw.bind_image_memory(image, memory, 0) }
        .inspect_err(|_| unsafe { raw.free_memory(memory) })?;
    device.guests.lock().insert(image, memory);
    Ok(())
}

pub(crate) unsafe extern "C" fn bind(
    device: vk::Device,
    count: u32,
    asked: *const vk::BindImageMemoryInfo<'_>,
) -> vk::Result {
    let Some(device) = known(device) else {
        return vk::Result::ERROR_DEVICE_LOST;
    };
    let asked = match count {
        0 => &[][..],
        count => unsafe { std::slice::from_raw_parts(asked, count as usize) },
    };
    let mut others = Vec::with_capacity(asked.len());
    for one in asked {
        let given = unsafe { chained::<vk::BindImageMemorySwapchainInfoKHR<'_>>(one.p_next) };
        let Some(given) = given.filter(|given| !given.swapchain.is_null()) else {
            others.push(*one);
            continue;
        };
        let place = find(given.swapchain).and_then(|swapchain| swapchain.place(given.image_index));
        let Some(place) = place else {
            return vk::Result::ERROR_SURFACE_LOST_KHR;
        };
        if let Err(error) = bind_to(&device, one.image, &place) {
            tracing::warn!("failed to put image in memory of swapchain: {error}");
            return error;
        }
    }
    if others.is_empty() {
        return vk::Result::SUCCESS;
    }
    result(unsafe { device.raw.bind_image_memory2(&others) })
}
