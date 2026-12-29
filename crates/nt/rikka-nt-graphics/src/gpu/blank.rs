use rikka_vulkan::vk;

use super::Format;

const GENERAL: vk::ImageLayout = vk::ImageLayout::GENERAL;

pub(crate) fn blank_image(
    raw: &rikka_vulkan::Device,
    commands: vk::CommandBuffer,
    image: vk::Image,
    range: vk::ImageSubresourceRange,
    format: Format,
) {
    if format.block > 1 {
        return;
    }
    unsafe {
        if range.aspect_mask.contains(vk::ImageAspectFlags::COLOR) {
            let zeros = vk::ClearColorValue::default();
            raw.cmd_clear_color_image(commands, image, GENERAL, &zeros, &[range]);
        } else {
            let zeros = vk::ClearDepthStencilValue::default();
            raw.cmd_clear_depth_stencil_image(commands, image, GENERAL, &zeros, &[range]);
        }
    }
}

pub(crate) fn first_layout(
    image: vk::Image,
    range: vk::ImageSubresourceRange,
) -> vk::ImageMemoryBarrier2<'static> {
    vk::ImageMemoryBarrier2::default()
        .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
        .dst_access_mask(vk::AccessFlags2::MEMORY_READ | vk::AccessFlags2::MEMORY_WRITE)
        .old_layout(vk::ImageLayout::UNDEFINED)
        .new_layout(GENERAL)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .image(image)
        .subresource_range(range)
}
