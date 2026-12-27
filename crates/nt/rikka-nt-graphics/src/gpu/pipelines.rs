use ash::vk;

use super::{Device, Error};

pub(crate) fn words(spirv: &[u8]) -> Vec<u32> {
    let words = spirv.as_chunks().0;
    words.iter().map(|word| u32::from_le_bytes(*word)).collect()
}

impl Device {
    pub(crate) fn module(&self, spirv: &[u32]) -> Result<vk::ShaderModule, Error> {
        let information = vk::ShaderModuleCreateInfo::default().code(spirv);
        Ok(unsafe { self.raw.create_shader_module(&information, None)? })
    }

    pub(crate) fn spirv_module(&self, spirv: &[u8]) -> Result<vk::ShaderModule, Error> {
        let words: Vec<u32> = spirv
            .as_chunks()
            .0
            .iter()
            .map(|word| u32::from_le_bytes(*word))
            .collect();
        self.module(&words)
    }

    pub(crate) fn compute_pipeline(
        &self,
        spirv: &[u32],
        layout: vk::PipelineLayout,
        wave_sizes: Option<(u32, u32)>,
    ) -> Result<vk::Pipeline, Error> {
        let [least, most] = self.abilities.lanes;
        let mut size = vk::PipelineShaderStageRequiredSubgroupSizeCreateInfo::default();
        let mut stage = vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::COMPUTE)
            .name(c"main");
        if let Some((wanted_least, wanted_most)) = wave_sizes {
            let wanted = most.min(wanted_most.max(wanted_least));
            if wanted < wanted_least.max(least) {
                return Err(Error::Call(vk::Result::ERROR_FEATURE_NOT_PRESENT));
            }
            size.required_subgroup_size = wanted;
            stage.flags |= vk::PipelineShaderStageCreateFlags::REQUIRE_FULL_SUBGROUPS;
            stage = stage.push_next(&mut size);
        }
        let module = self.module(spirv)?;
        let stage = stage.module(module);
        let information = vk::ComputePipelineCreateInfo::default()
            .flags(vk::PipelineCreateFlags::DESCRIPTOR_BUFFER_EXT)
            .stage(stage)
            .layout(layout);
        let made = self.pipeline(information);
        unsafe { self.raw.destroy_shader_module(module, None) };
        made
    }

    pub(crate) fn pipeline_with(
        &self,
        stages: &[(vk::ShaderStageFlags, impl AsRef<[u32]>)],
        information: vk::GraphicsPipelineCreateInfo<'_>,
        mut rendering: vk::PipelineRenderingCreateInfo<'_>,
    ) -> Result<vk::Pipeline, Error> {
        let modules = stages
            .iter()
            .map(|(_, spirv)| self.module(spirv.as_ref()))
            .collect::<Result<Vec<_>, _>>()?;
        let stages: Vec<_> = stages
            .iter()
            .zip(&modules)
            .map(|((stage, _), module)| {
                vk::PipelineShaderStageCreateInfo::default()
                    .stage(*stage)
                    .module(*module)
                    .name(c"main")
            })
            .collect();
        let flags = information.flags | vk::PipelineCreateFlags::DESCRIPTOR_BUFFER_EXT;
        let information = information
            .flags(flags)
            .stages(&stages)
            .push_next(&mut rendering);
        let made = self.pipeline(information);
        for module in modules {
            unsafe { self.raw.destroy_shader_module(module, None) };
        }
        made
    }
}
