use ash::{khr, vk};
use rikka_sync::Mutex;

use crate::Compressed;
use crate::kernels::Kernels;
use crate::regions::{Region, Regions};

const GROUP: u32 = 8;

/// What a device tells about itself that decoding depends on.
#[derive(Clone, Copy, Debug)]
pub struct Support {
    pub memory: vk::PhysicalDeviceMemoryProperties,
    pub storage_alignment: u64,
    pub uniform_alignment: u64,
}

/// A copy of blocks out of a buffer into a level of an image.
#[derive(Clone, Copy, Debug)]
pub struct Copy {
    pub format: Compressed,
    pub source: vk::Buffer,
    /// Where the blocks begin, in bytes.
    pub start: u64,
    /// How many pixels lie between two rows, or none if they are packed.
    pub row_length: u32,
    /// How many rows lie between two layers, or none if they are packed.
    pub image_height: u32,
    pub image: vk::Image,
    /// All layers of the level, as a view one can write to.
    pub view: vk::ImageView,
    pub layout: vk::ImageLayout,
    pub level: u32,
    pub first_layer: u32,
    pub layer_count: u32,
    pub origin: (u32, u32),
    pub extent: (u32, u32),
}

/// Decodes textures on one device.
#[derive(Debug)]
pub struct Decoder {
    kernels: Mutex<Kernels>,
    regions: Mutex<Regions>,
    memory_kind: u32,
    storage_alignment: u64,
    uniform_alignment: u64,
}

fn shared_memory(memory: &vk::PhysicalDeviceMemoryProperties) -> Option<u32> {
    let wanted = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
    let kinds = memory.memory_types_as_slice().iter();
    let found = kinds
        .enumerate()
        .find(|(_, kind)| kind.property_flags.contains(wanted));
    found.map(|(index, _)| index as u32)
}

impl Decoder {
    /// Prepares a device, which has push descriptors enabled.
    ///
    /// # Safety
    ///
    /// The device is alive.
    pub unsafe fn new(device: &ash::Device, support: &Support) -> Result<Self, vk::Result> {
        let memory_kind =
            shared_memory(&support.memory).ok_or(vk::Result::ERROR_FEATURE_NOT_PRESENT)?;
        Ok(Self {
            kernels: Mutex::new(unsafe { Kernels::new(device) }?),
            regions: Mutex::default(),
            memory_kind,
            storage_alignment: support.storage_alignment.max(size_of::<u32>() as u64),
            uniform_alignment: support.uniform_alignment.max(1),
        })
    }

    /// Records a copy, which leaves another pipeline and other descriptors bound
    /// for compute than before. The image is in the layout of the copy, where it
    /// is ready to be written by copies, before and after it.
    ///
    /// # Safety
    ///
    /// The objects are alive and of the device, the buffer may be read by
    /// shaders, and the commands are being recorded for a queue that computes.
    pub unsafe fn copy(
        &self,
        device: &ash::Device,
        push: &khr::push_descriptor::DeviceFn,
        commands: vk::CommandBuffer,
        copy: &Copy,
    ) -> Result<(), vk::Result> {
        let (width, height) = copy.format.block;
        let filled = |given: u32, own: u32| if given == 0 { own } else { given };
        let row_blocks = filled(copy.row_length, copy.extent.0).div_ceil(width);
        let layer_rows = filled(copy.image_height, copy.extent.1).div_ceil(height);
        let blocks = (
            copy.extent.0.div_ceil(width),
            copy.extent.1.div_ceil(height),
        );
        let bound = copy.start - copy.start % self.storage_alignment;
        let layer_blocks = u64::from(row_blocks) * u64::from(layer_rows);
        let last = layer_blocks * u64::from(copy.layer_count - 1)
            + u64::from(row_blocks) * u64::from(blocks.1 - 1)
            + u64::from(blocks.0);
        let region = Region {
            origin: copy.origin.into(),
            extent: copy.extent.into(),
            start: ((copy.start - bound) / size_of::<u32>() as u64) as u32,
            row_blocks,
            layer_blocks: layer_blocks as u32,
            first_layer: copy.first_layer,
        };
        let pipeline = self.kernels.lock().get(device, copy.format.kernel)?;
        let layout = self.kernels.lock().layout;
        let (parameters, at) =
            self.regions
                .lock()
                .place(device, self.memory_kind, self.uniform_alignment, region)?;

        let source = [vk::DescriptorBufferInfo::default()
            .buffer(copy.source)
            .offset(bound)
            .range(copy.start - bound + last * u64::from(copy.format.bytes))];
        let target = [vk::DescriptorImageInfo::default()
            .image_view(copy.view)
            .image_layout(vk::ImageLayout::GENERAL)];
        let parameters = [vk::DescriptorBufferInfo::default()
            .buffer(parameters)
            .offset(at)
            .range(size_of::<Region>() as u64)];
        let writes = [
            vk::WriteDescriptorSet::default()
                .dst_binding(0)
                .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                .buffer_info(&source),
            vk::WriteDescriptorSet::default()
                .dst_binding(1)
                .descriptor_type(vk::DescriptorType::STORAGE_IMAGE)
                .image_info(&target),
            vk::WriteDescriptorSet::default()
                .dst_binding(2)
                .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
                .buffer_info(&parameters),
        ];
        let range = vk::ImageSubresourceRange::default()
            .aspect_mask(vk::ImageAspectFlags::COLOR)
            .base_mip_level(copy.level)
            .level_count(1)
            .base_array_layer(copy.first_layer)
            .layer_count(copy.layer_count);
        let image = vk::ImageMemoryBarrier::default()
            .image(copy.image)
            .subresource_range(range)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED);
        let before = image
            .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
            .dst_access_mask(vk::AccessFlags::SHADER_WRITE)
            .old_layout(copy.layout)
            .new_layout(vk::ImageLayout::GENERAL);
        let after = image
            .src_access_mask(vk::AccessFlags::SHADER_WRITE)
            .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE | vk::AccessFlags::TRANSFER_READ)
            .old_layout(vk::ImageLayout::GENERAL)
            .new_layout(copy.layout);
        let readable = vk::MemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::TRANSFER_READ | vk::AccessFlags::TRANSFER_WRITE)
            .dst_access_mask(vk::AccessFlags::SHADER_READ);
        unsafe {
            device.cmd_pipeline_barrier(
                commands,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::DependencyFlags::empty(),
                &[readable],
                &[],
                &[before],
            );
            device.cmd_bind_pipeline(commands, vk::PipelineBindPoint::COMPUTE, pipeline);
            (push.cmd_push_descriptor_set_khr)(
                commands,
                vk::PipelineBindPoint::COMPUTE,
                layout,
                0,
                writes.len() as u32,
                writes.as_ptr(),
            );
            device.cmd_dispatch(
                commands,
                blocks.0.div_ceil(GROUP),
                blocks.1.div_ceil(GROUP),
                copy.layer_count,
            );
            device.cmd_pipeline_barrier(
                commands,
                vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[after],
            );
        }
        Ok(())
    }

    /// Makes a view of a level that [`Self::copy`] can write to.
    ///
    /// # Safety
    ///
    /// The device and the image are alive, and the image can be written by
    /// shaders in other formats than its own.
    pub unsafe fn view(
        device: &ash::Device,
        image: vk::Image,
        format: Compressed,
        level: u32,
    ) -> Result<vk::ImageView, vk::Result> {
        let mut usage = vk::ImageViewUsageCreateInfo::default().usage(vk::ImageUsageFlags::STORAGE);
        let information = vk::ImageViewCreateInfo::default()
            .push_next(&mut usage)
            .image(image)
            .view_type(vk::ImageViewType::TYPE_2D_ARRAY)
            .format(format.store)
            .subresource_range(vk::ImageSubresourceRange {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                base_mip_level: level,
                level_count: 1,
                base_array_layer: 0,
                layer_count: vk::REMAINING_ARRAY_LAYERS,
            });
        unsafe { device.create_image_view(&information, None) }
    }

    /// Frees what was made on the device.
    ///
    /// # Safety
    ///
    /// The device is alive, and no commands of this are run any more.
    pub unsafe fn destroy(&self, device: &ash::Device) {
        unsafe {
            self.kernels.lock().destroy(device);
            self.regions.lock().destroy(device);
        }
    }
}
