use ash::vk;

use super::{Device, Error};

const DYNAMIC: [vk::DynamicState; 37] = [
    vk::DynamicState::VIEWPORT_WITH_COUNT,
    vk::DynamicState::SCISSOR_WITH_COUNT,
    vk::DynamicState::LINE_WIDTH,
    vk::DynamicState::DEPTH_BIAS,
    vk::DynamicState::BLEND_CONSTANTS,
    vk::DynamicState::DEPTH_BOUNDS,
    vk::DynamicState::STENCIL_COMPARE_MASK,
    vk::DynamicState::STENCIL_WRITE_MASK,
    vk::DynamicState::STENCIL_REFERENCE,
    vk::DynamicState::CULL_MODE,
    vk::DynamicState::FRONT_FACE,
    vk::DynamicState::PRIMITIVE_TOPOLOGY,
    vk::DynamicState::DEPTH_TEST_ENABLE,
    vk::DynamicState::DEPTH_WRITE_ENABLE,
    vk::DynamicState::DEPTH_COMPARE_OP,
    vk::DynamicState::DEPTH_BOUNDS_TEST_ENABLE,
    vk::DynamicState::STENCIL_TEST_ENABLE,
    vk::DynamicState::STENCIL_OP,
    vk::DynamicState::RASTERIZER_DISCARD_ENABLE,
    vk::DynamicState::DEPTH_BIAS_ENABLE,
    vk::DynamicState::PRIMITIVE_RESTART_ENABLE,
    vk::DynamicState::LOGIC_OP_EXT,
    vk::DynamicState::PATCH_CONTROL_POINTS_EXT,
    vk::DynamicState::VERTEX_INPUT_EXT,
    vk::DynamicState::TESSELLATION_DOMAIN_ORIGIN_EXT,
    vk::DynamicState::DEPTH_CLAMP_ENABLE_EXT,
    vk::DynamicState::POLYGON_MODE_EXT,
    vk::DynamicState::RASTERIZATION_SAMPLES_EXT,
    vk::DynamicState::SAMPLE_MASK_EXT,
    vk::DynamicState::ALPHA_TO_COVERAGE_ENABLE_EXT,
    vk::DynamicState::ALPHA_TO_ONE_ENABLE_EXT,
    vk::DynamicState::LOGIC_OP_ENABLE_EXT,
    vk::DynamicState::COLOR_BLEND_ENABLE_EXT,
    vk::DynamicState::COLOR_BLEND_EQUATION_EXT,
    vk::DynamicState::COLOR_WRITE_MASK_EXT,
    vk::DynamicState::RASTERIZATION_STREAM_EXT,
    vk::DynamicState::DEPTH_CLIP_ENABLE_EXT,
];

pub(crate) fn words(spirv: &[u8]) -> Vec<u32> {
    let words = spirv.as_chunks().0;
    words.iter().map(|word| u32::from_le_bytes(*word)).collect()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Attachments {
    pub(crate) colors: [vk::Format; 8],
    pub(crate) color_count: usize,
    pub(crate) depth: vk::Format,
    pub(crate) stencil: vk::Format,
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
        let information = [vk::ComputePipelineCreateInfo::default()
            .flags(vk::PipelineCreateFlags::DESCRIPTOR_BUFFER_EXT)
            .stage(stage)
            .layout(layout)];
        let cache = vk::PipelineCache::null();
        let made = unsafe { self.raw.create_compute_pipelines(cache, &information, None) };
        unsafe { self.raw.destroy_shader_module(module, None) };
        Ok(made.map_err(|(_, error)| error)?[0])
    }

    pub(crate) fn graphics_pipeline(
        &self,
        stages: &[(vk::ShaderStageFlags, Vec<u32>)],
        attachments: &Attachments,
        layout: vk::PipelineLayout,
    ) -> Result<vk::Pipeline, Error> {
        let rendering = vk::PipelineRenderingCreateInfo::default()
            .color_attachment_formats(&attachments.colors[..attachments.color_count])
            .depth_attachment_format(attachments.depth)
            .stencil_attachment_format(attachments.stencil);
        let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&DYNAMIC);
        let assembly = vk::PipelineInputAssemblyStateCreateInfo::default()
            .topology(vk::PrimitiveTopology::TRIANGLE_LIST);
        let tessellation = vk::PipelineTessellationStateCreateInfo::default();
        let viewport = vk::PipelineViewportStateCreateInfo::default();
        let raster = vk::PipelineRasterizationStateCreateInfo::default();
        let samples = vk::PipelineMultisampleStateCreateInfo::default()
            .rasterization_samples(vk::SampleCountFlags::TYPE_1);
        let depth = vk::PipelineDepthStencilStateCreateInfo::default();
        let blend = vk::PipelineColorBlendStateCreateInfo {
            attachment_count: attachments.color_count as u32,
            ..vk::PipelineColorBlendStateCreateInfo::default()
        };
        let has_patches = stages
            .iter()
            .any(|(stage, _)| *stage == vk::ShaderStageFlags::TESSELLATION_CONTROL);
        let assembly = if has_patches {
            assembly.topology(vk::PrimitiveTopology::PATCH_LIST)
        } else {
            assembly
        };
        let information = vk::GraphicsPipelineCreateInfo::default()
            .input_assembly_state(&assembly)
            .tessellation_state(&tessellation)
            .viewport_state(&viewport)
            .rasterization_state(&raster)
            .multisample_state(&samples)
            .depth_stencil_state(&depth)
            .color_blend_state(&blend)
            .dynamic_state(&dynamic)
            .layout(layout);
        self.pipeline_with(stages, information, rendering)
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
        let information = [information
            .flags(flags)
            .stages(&stages)
            .push_next(&mut rendering)];
        let cache = vk::PipelineCache::null();
        let made = unsafe {
            self.raw
                .create_graphics_pipelines(cache, &information, None)
        };
        for module in modules {
            unsafe { self.raw.destroy_shader_module(module, None) };
        }
        Ok(made.map_err(|(_, error)| error)?[0])
    }
}
