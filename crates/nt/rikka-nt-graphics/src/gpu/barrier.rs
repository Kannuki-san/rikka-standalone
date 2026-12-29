use rikka_vulkan::vk;

use super::Device;

pub(crate) const EVERYTHING: vk::MemoryBarrier2<'static> = vk::MemoryBarrier2 {
    s_type: vk::StructureType::MEMORY_BARRIER_2,
    p_next: std::ptr::null(),
    src_stage_mask: vk::PipelineStageFlags2::ALL_COMMANDS,
    src_access_mask: vk::AccessFlags2::MEMORY_WRITE,
    dst_stage_mask: vk::PipelineStageFlags2::ALL_COMMANDS,
    dst_access_mask: vk::AccessFlags2::MEMORY_READ.union(vk::AccessFlags2::MEMORY_WRITE),
    _marker: std::marker::PhantomData,
};

impl Device {
    pub(crate) fn put_barrier(&self, commands: vk::CommandBuffer, barrier: vk::MemoryBarrier2<'_>) {
        let barriers = [barrier];
        let dependency = vk::DependencyInfo::default().memory_barriers(&barriers);
        unsafe { self.raw.cmd_pipeline_barrier2(commands, &dependency) };
    }
}
