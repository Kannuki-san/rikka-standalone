use rikka_vulkan::vk;

use crate::core::device::RenderDevice;
use crate::core::shader::ShaderCode;
use crate::error::Result;

pub fn create_compute_pipeline(device: &RenderDevice, spirv: &[u8]) -> Result<vk::Pipeline> {
    let code = ShaderCode::new(spirv)?;
    let mut linked = code.linked(device);
    let stage = linked.stage(vk::ShaderStageFlags::COMPUTE);
    device.build_compute_pipeline(&vk::ComputePipelineCreateInfo::default().stage(stage))
}

pub fn groups(total: u32, local: u32) -> u32 {
    total.div_ceil(local).max(1)
}

pub fn widest_row(device: &RenderDevice) -> u32 {
    device.limits().max_compute_work_group_count[0].max(1)
}

pub fn rows(groups: u32, widest: u32) -> (u32, u32) {
    (groups.min(widest), groups.div_ceil(widest))
}
