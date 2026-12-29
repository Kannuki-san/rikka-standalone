use std::sync::Arc;

use rikka_vulkan::vk;

use crate::draw::arena::Move;
use rikka_gpu::core::barrier::MemoryAccess;
use rikka_gpu::core::buffer::GpuBuffer;
use rikka_gpu::core::copies::memory_copy;
use rikka_gpu::core::device::RenderDevice;
use rikka_gpu::core::frame_ctx::GpuFrameCtx;
use rikka_gpu::core::memory::Placement;
use rikka_gpu::core::runtime::Recycler;
use rikka_gpu::error::Result;

#[derive(Default)]
pub(crate) struct Shuffle {
    scratch: Option<GpuBuffer>,
    parts: Vec<[vk::DeviceSize; 4]>,
    out: Vec<vk::DeviceMemoryCopyKHR<'static>>,
    back: Vec<vk::DeviceMemoryCopyKHR<'static>>,
}

impl Shuffle {
    pub(crate) fn trim(&mut self, recycler: &mut Recycler<'_>) {
        if let Some(scratch) = self.scratch.take() {
            recycler.retire.defer(recycler.value, Box::new(scratch));
        }
    }

    pub(crate) fn apply(
        &mut self,
        device: &Arc<RenderDevice>,
        ctx: &mut GpuFrameCtx<'_>,
        buffer: &GpuBuffer,
        moves: &[Move],
        stride: vk::DeviceSize,
    ) -> Result<bool> {
        self.parts.clear();
        let mut parked: vk::DeviceSize = 0;
        for moved in moves.iter().filter(|moved| moved.from != moved.to) {
            let unit = |at: u32| vk::DeviceSize::from(at) * stride;
            let (from, to) = (unit(moved.from), unit(moved.to));
            let size = unit(moved.count)
                .min(buffer.size().saturating_sub(from))
                .min(buffer.size().saturating_sub(to));
            if size == 0 {
                continue;
            }
            self.parts.push([from, parked, to, size]);
            parked += size;
        }
        if parked == 0 {
            return Ok(false);
        }
        self.make_room(device, ctx, parked)?;
        let scratch = self.scratch.as_ref().expect("scratch buffer has room");
        let (home, aside) = (buffer.address(), scratch.address());
        self.out.clear();
        self.back.clear();
        for &[from, parked, to, size] in &self.parts {
            self.out
                .push(memory_copy(home + from, aside + parked, size));
            self.back.push(memory_copy(aside + parked, home + to, size));
        }

        let copy = vk::PipelineStageFlags2::COPY;
        let read = MemoryAccess::new(copy, vk::AccessFlags2::TRANSFER_READ);
        let write = MemoryAccess::new(copy, vk::AccessFlags2::TRANSFER_WRITE);
        let users = copy | vk::PipelineStageFlags2::VERTEX_SHADER;
        let either = MemoryAccess::new(copy, read.access | write.access);
        ctx.begin_pass("rikka.instances.shuffle");
        ctx.memory_barrier(MemoryAccess::new(users, write.access), either);
        ctx.device.copy_memory(ctx.cmd, &self.out);
        ctx.memory_barrier(write, either);
        ctx.device.copy_memory(ctx.cmd, &self.back);
        ctx.memory_barrier(
            write,
            MemoryAccess::new(users, either.access | vk::AccessFlags2::SHADER_STORAGE_READ),
        );
        ctx.end_pass();
        Ok(true)
    }

    fn make_room(
        &mut self,
        device: &Arc<RenderDevice>,
        ctx: &mut GpuFrameCtx<'_>,
        size: vk::DeviceSize,
    ) -> Result<()> {
        if self
            .scratch
            .as_ref()
            .is_none_or(|scratch| scratch.size() < size)
        {
            let grown = GpuBuffer::new(
                device.clone(),
                "rikka.instances.scratch",
                size.next_power_of_two(),
                Placement::Device,
            )?;
            if let Some(old) = self.scratch.replace(grown) {
                ctx.retire.defer(ctx.frame_value, Box::new(old));
            }
        }
        Ok(())
    }
}
