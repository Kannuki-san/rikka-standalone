use ash::{khr, vk};
use rikka_android_textures::{Compressed, Copy, Decoder, Support};

pub(crate) struct Device {
    _entry: ash::Entry,
    instance: ash::Instance,
    device: ash::Device,
    push: khr::push_descriptor::DeviceFn,
    memory: vk::PhysicalDeviceMemoryProperties,
    queue: vk::Queue,
    pool: vk::CommandPool,
    decoder: Decoder,
}

const COLOR: vk::ImageSubresourceLayers = vk::ImageSubresourceLayers {
    aspect_mask: vk::ImageAspectFlags::COLOR,
    mip_level: 0,
    base_array_layer: 0,
    layer_count: 1,
};
const SOURCE_START: u64 = 32;

fn pixel_bytes(format: vk::Format) -> u64 {
    match format {
        vk::Format::R16_UNORM | vk::Format::R16_SNORM => 2,
        _ => 4,
    }
}

impl Device {
    pub(crate) fn new() -> Self {
        unsafe {
            let entry = ash::Entry::load().unwrap();
            let application = vk::ApplicationInfo::default().api_version(vk::API_VERSION_1_3);
            let information = vk::InstanceCreateInfo::default().application_info(&application);
            let instance = entry.create_instance(&information, None).unwrap();
            let physical = instance.enumerate_physical_devices().unwrap()[0];
            let limits = instance.get_physical_device_properties(physical).limits;
            let memory = instance.get_physical_device_memory_properties(physical);
            let queues = [vk::DeviceQueueCreateInfo::default().queue_priorities(&[1.0])];
            let features = instance.get_physical_device_features(physical);
            let extensions = [khr::push_descriptor::NAME.as_ptr()];
            let information = vk::DeviceCreateInfo::default()
                .queue_create_infos(&queues)
                .enabled_features(&features)
                .enabled_extension_names(&extensions);
            let device = instance
                .create_device(physical, &information, None)
                .unwrap();
            let push = khr::push_descriptor::Device::new(&instance, &device);
            let pool = device
                .create_command_pool(&vk::CommandPoolCreateInfo::default(), None)
                .unwrap();
            let support = Support {
                memory,
                storage_alignment: limits.min_storage_buffer_offset_alignment,
                uniform_alignment: limits.min_uniform_buffer_offset_alignment,
            };
            Self {
                queue: device.get_device_queue(0, 0),
                decoder: Decoder::new(&device, &support).unwrap(),
                push: push.fp().clone(),
                _entry: entry,
                instance,
                device,
                memory,
                pool,
            }
        }
    }

    unsafe fn allocate(
        &self,
        needs: vk::MemoryRequirements,
        wanted: vk::MemoryPropertyFlags,
    ) -> vk::DeviceMemory {
        let kinds = self.memory.memory_types_as_slice();
        let kind = (0..kinds.len())
            .find(|index| {
                needs.memory_type_bits & 1 << index != 0
                    && kinds[*index].property_flags.contains(wanted)
            })
            .unwrap();
        let information = vk::MemoryAllocateInfo::default()
            .allocation_size(needs.size)
            .memory_type_index(kind as u32);
        unsafe { self.device.allocate_memory(&information, None) }.unwrap()
    }

    unsafe fn buffer(&self, size: u64) -> (vk::Buffer, vk::DeviceMemory) {
        let usage = vk::BufferUsageFlags::STORAGE_BUFFER
            | vk::BufferUsageFlags::TRANSFER_SRC
            | vk::BufferUsageFlags::TRANSFER_DST;
        let information = vk::BufferCreateInfo::default().size(size).usage(usage);
        unsafe {
            let buffer = self.device.create_buffer(&information, None).unwrap();
            let needs = self.device.get_buffer_memory_requirements(buffer);
            let wanted =
                vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
            let memory = self.allocate(needs, wanted);
            self.device.bind_buffer_memory(buffer, memory, 0).unwrap();
            (buffer, memory)
        }
    }

    unsafe fn image(
        &self,
        format: vk::Format,
        extent: (u32, u32),
        usage: vk::ImageUsageFlags,
        flags: vk::ImageCreateFlags,
    ) -> (vk::Image, vk::DeviceMemory) {
        let information = vk::ImageCreateInfo::default()
            .flags(flags)
            .image_type(vk::ImageType::TYPE_2D)
            .format(format)
            .extent(vk::Extent3D {
                width: extent.0,
                height: extent.1,
                depth: 1,
            })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .usage(usage);
        unsafe {
            let image = self.device.create_image(&information, None).unwrap();
            let needs = self.device.get_image_memory_requirements(image);
            let memory = self.allocate(needs, vk::MemoryPropertyFlags::empty());
            self.device.bind_image_memory(image, memory, 0).unwrap();
            (image, memory)
        }
    }

    unsafe fn change(
        &self,
        commands: vk::CommandBuffer,
        image: vk::Image,
        from: vk::ImageLayout,
        to: vk::ImageLayout,
    ) {
        let all = vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE;
        let barrier = vk::ImageMemoryBarrier::default()
            .image(image)
            .old_layout(from)
            .new_layout(to)
            .src_access_mask(all)
            .dst_access_mask(all)
            .subresource_range(vk::ImageSubresourceRange {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                base_mip_level: 0,
                level_count: 1,
                base_array_layer: 0,
                layer_count: 1,
            });
        unsafe {
            self.device.cmd_pipeline_barrier(
                commands,
                vk::PipelineStageFlags::ALL_COMMANDS,
                vk::PipelineStageFlags::ALL_COMMANDS,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[barrier],
            );
        }
    }

    unsafe fn run(
        &self,
        format: vk::Format,
        extent: (u32, u32),
        bytes: &[u8],
        record: impl FnOnce(vk::CommandBuffer, vk::Buffer) -> vk::Image,
    ) -> Vec<u8> {
        unsafe {
            let (source, source_memory) = self.buffer(SOURCE_START + bytes.len() as u64);
            let address = self
                .device
                .map_memory(
                    source_memory,
                    SOURCE_START,
                    vk::WHOLE_SIZE,
                    vk::MemoryMapFlags::empty(),
                )
                .unwrap();
            address
                .cast::<u8>()
                .copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
            let len = u64::from(extent.0 * extent.1) * pixel_bytes(format);
            let (result, result_memory) = self.buffer(len);
            let information = vk::CommandBufferAllocateInfo::default()
                .command_pool(self.pool)
                .command_buffer_count(1);
            let commands = self.device.allocate_command_buffers(&information).unwrap()[0];
            self.device
                .begin_command_buffer(commands, &vk::CommandBufferBeginInfo::default())
                .unwrap();
            let image = record(commands, source);
            let region = vk::BufferImageCopy::default()
                .image_subresource(COLOR)
                .image_extent(vk::Extent3D {
                    width: extent.0,
                    height: extent.1,
                    depth: 1,
                });
            let layout = vk::ImageLayout::TRANSFER_SRC_OPTIMAL;
            self.device
                .cmd_copy_image_to_buffer(commands, image, layout, result, &[region]);
            self.device.end_command_buffer(commands).unwrap();
            let all = [commands];
            let submission = vk::SubmitInfo::default().command_buffers(&all);
            self.device
                .queue_submit(self.queue, &[submission], vk::Fence::null())
                .unwrap();
            self.device.queue_wait_idle(self.queue).unwrap();
            let address = self
                .device
                .map_memory(
                    result_memory,
                    0,
                    vk::WHOLE_SIZE,
                    vk::MemoryMapFlags::empty(),
                )
                .unwrap();
            std::slice::from_raw_parts(address.cast::<u8>(), len as usize).to_vec()
        }
    }

    pub(crate) fn decoded(
        &self,
        compressed: Compressed,
        extent: (u32, u32),
        bytes: &[u8],
    ) -> Vec<u8> {
        let usage = vk::ImageUsageFlags::TRANSFER_SRC
            | vk::ImageUsageFlags::TRANSFER_DST
            | vk::ImageUsageFlags::STORAGE;
        let flags = vk::ImageCreateFlags::MUTABLE_FORMAT | vk::ImageCreateFlags::EXTENDED_USAGE;
        unsafe {
            let (image, _) = self.image(compressed.plain, extent, usage, flags);
            let view = Decoder::view(&self.device, image, compressed, 0).unwrap();
            self.run(compressed.plain, extent, bytes, |commands, source| {
                let (nothing, filled, read) = (
                    vk::ImageLayout::UNDEFINED,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                );
                self.change(commands, image, nothing, filled);
                let half = extent.1 / compressed.block.1 / 2 * compressed.block.1;
                let row_bytes = extent.0 / compressed.block.0 * compressed.bytes;
                for (top, height) in [(0, half), (half, extent.1 - half)] {
                    let copy = Copy {
                        format: compressed,
                        source,
                        start: SOURCE_START + u64::from(top / compressed.block.1 * row_bytes),
                        row_length: 0,
                        image_height: 0,
                        image,
                        view,
                        layout: filled,
                        level: 0,
                        first_layer: 0,
                        layer_count: 1,
                        origin: (0, top),
                        extent: (extent.0, height),
                    };
                    self.decoder
                        .copy(&self.device, &self.push, commands, &copy)
                        .unwrap();
                }
                self.change(commands, image, filled, read);
                image
            })
        }
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        unsafe {
            self.device.device_wait_idle().unwrap();
            self.decoder.destroy(&self.device);
            self.device.destroy_command_pool(self.pool, None);
            self.device.destroy_device(None);
            self.instance.destroy_instance(None);
        }
    }
}
