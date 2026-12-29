use rikka_spirv::Shader;
use rikka_vulkan::vk;

use super::heaps::Mappings;
use super::{Device, Error};

#[derive(Debug)]
pub(crate) struct LinkedShader<'a> {
    code: Option<vk::ShaderModuleCreateInfo<'a>>,
    mappings: vk::ShaderDescriptorSetAndBindingMappingInfoEXT<'a>,
}

impl<'a> LinkedShader<'a> {
    pub(crate) fn new(words: &'a [u32], mappings: &'a Mappings) -> Self {
        Self {
            code: Some(vk::ShaderModuleCreateInfo::default().code(words)),
            mappings: mappings.list(),
        }
    }

    pub(crate) fn kept(mappings: &'a Mappings) -> Self {
        Self {
            code: None,
            mappings: mappings.list(),
        }
    }

    pub(crate) fn stage(
        &'a mut self,
        stage: vk::ShaderStageFlags,
    ) -> vk::PipelineShaderStageCreateInfo<'a> {
        let information = vk::PipelineShaderStageCreateInfo::default()
            .stage(stage)
            .name(c"main")
            .push_next(&mut self.mappings);
        match &mut self.code {
            Some(code) => information.push_next(code),
            None => information,
        }
    }
}

pub(crate) fn words(shader: &Shader) -> Vec<u32> {
    rikka_spirv::words(shader.spirv).expect("built shaders are whole words")
}

pub(crate) struct ScreenPipeline<'a> {
    pub(crate) shaders: [&'a Shader; 2],
    pub(crate) topology: vk::PrimitiveTopology,
    pub(crate) blending: &'a [vk::PipelineColorBlendAttachmentState],
    pub(crate) depth: vk::PipelineDepthStencilStateCreateInfo<'a>,
    pub(crate) rendering: vk::PipelineRenderingCreateInfo<'a>,
}

impl Device {
    pub(crate) fn compute_pipeline(
        &self,
        spirv: &[u32],
        mappings: &Mappings,
        wave_sizes: Option<(u32, u32)>,
    ) -> Result<vk::Pipeline, Error> {
        let [least, most] = self.abilities.lanes;
        let mut size = vk::PipelineShaderStageRequiredSubgroupSizeCreateInfo::default();
        let mut shader = LinkedShader::new(spirv, mappings);
        let mut stage = shader.stage(vk::ShaderStageFlags::COMPUTE);
        if let Some((wanted_least, wanted_most)) = wave_sizes {
            let wanted = most.min(wanted_most.max(wanted_least));
            if wanted < wanted_least.max(least) {
                return Err(Error::Call(vk::Result::ERROR_FEATURE_NOT_PRESENT));
            }
            size.required_subgroup_size = wanted;
            stage.flags |= vk::PipelineShaderStageCreateFlags::REQUIRE_FULL_SUBGROUPS;
            stage = stage.push_next(&mut size);
        }
        self.pipeline(vk::ComputePipelineCreateInfo::default().stage(stage))
    }

    pub(crate) fn pipeline_with(
        &self,
        stages: &[(vk::ShaderStageFlags, impl AsRef<[u32]>)],
        mappings: &Mappings,
        information: vk::GraphicsPipelineCreateInfo<'_>,
        mut rendering: vk::PipelineRenderingCreateInfo<'_>,
    ) -> Result<vk::Pipeline, Error> {
        let mut shaders: Vec<_> = { stages.iter() }
            .map(|(_, spirv)| LinkedShader::new(spirv.as_ref(), mappings))
            .collect();
        let stages: Vec<_> = { stages.iter().zip(&mut shaders) }
            .map(|((stage, _), shader)| shader.stage(*stage))
            .collect();
        self.pipeline(information.stages(&stages).push_next(&mut rendering))
    }

    pub(crate) fn screen_pipeline(
        &self,
        asked: &ScreenPipeline<'_>,
        mappings: &Mappings,
    ) -> Result<vk::Pipeline, Error> {
        let [vertex, fragment] = asked.shaders.map(words);
        let stages = [
            (vk::ShaderStageFlags::VERTEX, vertex),
            (vk::ShaderStageFlags::FRAGMENT, fragment),
        ];
        let vertices = vk::PipelineVertexInputStateCreateInfo::default();
        let assembly = vk::PipelineInputAssemblyStateCreateInfo::default().topology(asked.topology);
        let viewport = vk::PipelineViewportStateCreateInfo::default()
            .viewport_count(1)
            .scissor_count(1);
        let raster = vk::PipelineRasterizationStateCreateInfo::default().line_width(1.0);
        let samples = vk::PipelineMultisampleStateCreateInfo::default()
            .rasterization_samples(vk::SampleCountFlags::TYPE_1);
        let blend = vk::PipelineColorBlendStateCreateInfo::default().attachments(asked.blending);
        let dynamic = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
        let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic);
        let information = vk::GraphicsPipelineCreateInfo::default()
            .vertex_input_state(&vertices)
            .input_assembly_state(&assembly)
            .viewport_state(&viewport)
            .rasterization_state(&raster)
            .multisample_state(&samples)
            .depth_stencil_state(&asked.depth)
            .color_blend_state(&blend)
            .dynamic_state(&dynamic);
        self.pipeline_with(&stages, mappings, information, asked.rendering)
    }
}
