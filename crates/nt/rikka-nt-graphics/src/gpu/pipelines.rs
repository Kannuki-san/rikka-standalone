use ash::vk;

use super::heaps::{IN_HEAPS, Mapped, Mappings};
use super::{Device, Error};

#[derive(Clone, Copy, Debug)]
pub(crate) enum Binding<'a> {
    Sets(vk::PipelineLayout),
    Heaps(&'a Mappings),
}

impl<'a> Binding<'a> {
    pub(crate) fn layout(self) -> vk::PipelineLayout {
        match self {
            Self::Sets(layout) => layout,
            Self::Heaps(_) => vk::PipelineLayout::null(),
        }
    }

    pub(crate) fn flags(self) -> (vk::PipelineCreateFlags, u64) {
        match self {
            Self::Sets(_) => (vk::PipelineCreateFlags::DESCRIPTOR_BUFFER_EXT, 0),
            Self::Heaps(_) => (vk::PipelineCreateFlags::empty(), IN_HEAPS),
        }
    }

    pub(crate) fn mapped(self, stage_count: usize) -> Vec<Mapped<'a>> {
        match self {
            Self::Sets(_) => Vec::new(),
            Self::Heaps(mappings) => (0..stage_count).map(|_| mappings.list()).collect(),
        }
    }

    pub(crate) fn chained<'s>(
        stages: impl Iterator<Item = vk::PipelineShaderStageCreateInfo<'s>>,
        mapped: &'s mut [Mapped<'a>],
    ) -> Vec<vk::PipelineShaderStageCreateInfo<'s>> {
        let mut mapped = mapped.iter_mut();
        stages
            .map(|stage| match mapped.next() {
                Some(mapped) => mapped.chained_to(stage),
                None => stage,
            })
            .collect()
    }
}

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
        binding: Binding<'_>,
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
        let mut mapped = binding.mapped(1);
        let stage = Binding::chained([stage.module(module)].into_iter(), &mut mapped)[0];
        let (flags, more_flags) = binding.flags();
        let information = vk::ComputePipelineCreateInfo::default()
            .flags(flags)
            .stage(stage)
            .layout(binding.layout());
        let made = self.pipeline_flagged(information, more_flags);
        unsafe { self.raw.destroy_shader_module(module, None) };
        made
    }

    pub(crate) fn pipeline_with(
        &self,
        stages: &[(vk::ShaderStageFlags, impl AsRef<[u32]>)],
        binding: Binding<'_>,
        information: vk::GraphicsPipelineCreateInfo<'_>,
        mut rendering: vk::PipelineRenderingCreateInfo<'_>,
    ) -> Result<vk::Pipeline, Error> {
        let modules = stages
            .iter()
            .map(|(_, spirv)| self.module(spirv.as_ref()))
            .collect::<Result<Vec<_>, _>>()?;
        let mut mapped = binding.mapped(stages.len());
        let stages = stages.iter().zip(&modules).map(|((stage, _), module)| {
            vk::PipelineShaderStageCreateInfo::default()
                .stage(*stage)
                .module(*module)
                .name(c"main")
        });
        let stages = Binding::chained(stages, &mut mapped);
        let (flags, more_flags) = binding.flags();
        let information = information
            .flags(information.flags | flags)
            .layout(binding.layout())
            .stages(&stages)
            .push_next(&mut rendering);
        let made = self.pipeline_flagged(information, more_flags);
        for module in modules {
            unsafe { self.raw.destroy_shader_module(module, None) };
        }
        made
    }
}
