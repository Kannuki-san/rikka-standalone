use std::collections::HashMap;

use ash::vk;

const CHUNK: u64 = 1 << 16;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Region {
    pub(crate) origin: [u32; 2],
    pub(crate) extent: [u32; 2],
    pub(crate) start: u32,
    pub(crate) row_blocks: u32,
    pub(crate) layer_blocks: u32,
    pub(crate) first_layer: u32,
}

#[derive(Debug)]
struct Chunk {
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    address: *mut u8,
}

unsafe impl Send for Chunk {}

#[derive(Debug, Default)]
pub(crate) struct Regions {
    chunks: Vec<Chunk>,
    used: u64,
    known: HashMap<Region, (vk::Buffer, u64)>,
}

impl Regions {
    pub(crate) fn place(
        &mut self,
        device: &ash::Device,
        memory_kind: u32,
        alignment: u64,
        region: Region,
    ) -> Result<(vk::Buffer, u64), vk::Result> {
        if let Some(place) = self.known.get(&region) {
            return Ok(*place);
        }
        if self.chunks.is_empty() || self.used + size_of::<Region>() as u64 > CHUNK {
            self.chunks.push(unsafe { chunk(device, memory_kind) }?);
            self.used = 0;
        }
        let at = self.used;
        let chunk = &self.chunks[self.chunks.len() - 1];
        unsafe {
            chunk
                .address
                .add(at as usize)
                .cast::<Region>()
                .write(region)
        };
        self.used = (at + size_of::<Region>() as u64).next_multiple_of(alignment);
        self.known.insert(region, (chunk.buffer, at));
        Ok((chunk.buffer, at))
    }

    pub(crate) unsafe fn destroy(&mut self, device: &ash::Device) {
        for chunk in self.chunks.drain(..) {
            unsafe {
                device.destroy_buffer(chunk.buffer, None);
                device.free_memory(chunk.memory, None);
            }
        }
        self.known.clear();
    }
}

unsafe fn chunk(device: &ash::Device, memory_kind: u32) -> Result<Chunk, vk::Result> {
    let information = vk::BufferCreateInfo::default()
        .size(CHUNK)
        .usage(vk::BufferUsageFlags::UNIFORM_BUFFER);
    unsafe {
        let buffer = device.create_buffer(&information, None)?;
        let needs = device.get_buffer_memory_requirements(buffer);
        let information = vk::MemoryAllocateInfo::default()
            .allocation_size(needs.size)
            .memory_type_index(memory_kind);
        let made = device
            .allocate_memory(&information, None)
            .and_then(|memory| {
                device
                    .bind_buffer_memory(buffer, memory, 0)
                    .and_then(|()| {
                        device.map_memory(memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())
                    })
                    .inspect_err(|_| device.free_memory(memory, None))
                    .map(|address| Chunk {
                        buffer,
                        memory,
                        address: address.cast(),
                    })
            });
        made.inspect_err(|_| device.destroy_buffer(buffer, None))
    }
}
