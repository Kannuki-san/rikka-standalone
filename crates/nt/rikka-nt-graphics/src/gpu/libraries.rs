use ash::vk;

use super::binaries::{CAPTURES, Opened};
use super::kept::PipelineInformation;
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Attachments {
    pub(crate) colors: [vk::Format; 8],
    pub(crate) color_count: usize,
    pub(crate) depth: vk::Format,
    pub(crate) stencil: vk::Format,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Part<'a> {
    Vertices,
    Shapes,
    Pixels,
    Targets(&'a Attachments),
}

impl Part<'_> {
    fn flags(self) -> vk::GraphicsPipelineLibraryFlagsEXT {
        match self {
            Self::Vertices => vk::GraphicsPipelineLibraryFlagsEXT::VERTEX_INPUT_INTERFACE,
            Self::Shapes => vk::GraphicsPipelineLibraryFlagsEXT::PRE_RASTERIZATION_SHADERS,
            Self::Pixels => vk::GraphicsPipelineLibraryFlagsEXT::FRAGMENT_SHADER,
            Self::Targets(_) => vk::GraphicsPipelineLibraryFlagsEXT::FRAGMENT_OUTPUT_INTERFACE,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Code<'a> {
    Spirv(&'a [(vk::ShaderStageFlags, &'a [u32])]),
    Kept(&'a [vk::ShaderStageFlags], &'a Opened<'a>),
}

fn modules<'a>(code: Code<'a>) -> Vec<(vk::ShaderStageFlags, vk::ShaderModuleCreateInfo<'a>)> {
    match code {
        Code::Spirv(stages) => { stages.iter() }
            .map(|(stage, words)| (*stage, vk::ShaderModuleCreateInfo::default().code(words)))
            .collect(),
        Code::Kept(stages, _) => { stages.iter() }
            .map(|stage| (*stage, vk::ShaderModuleCreateInfo::default()))
            .collect(),
    }
}

fn stages<'a>(
    modules: &'a mut [(vk::ShaderStageFlags, vk::ShaderModuleCreateInfo<'_>)],
) -> Vec<vk::PipelineShaderStageCreateInfo<'a>> {
    modules
        .iter_mut()
        .map(|(stage, module)| {
            let information = vk::PipelineShaderStageCreateInfo::default()
                .stage(*stage)
                .name(c"main");
            if module.code_size == 0 {
                information
            } else {
                information.push_next(module)
            }
        })
        .collect()
}

impl Device {
    fn library_flags(&self, code: Code<'_>, more: vk::PipelineCreateFlags2KHR) -> u64 {
        let captures = matches!(code, Code::Spirv(stages) if !stages.is_empty());
        let mut flags = (vk::PipelineCreateFlags2KHR::DESCRIPTOR_BUFFER_EXT | more).as_raw();
        if captures && self.binaries.is_some() {
            flags |= CAPTURES;
        }
        flags
    }

    pub(crate) fn library(&self, part: Part<'_>, code: Code<'_>) -> Result<vk::Pipeline, Error> {
        let mut dynamic = DYNAMIC.to_vec();
        if self.abilities.has_conservative_raster {
            dynamic.extend([
                vk::DynamicState::CONSERVATIVE_RASTERIZATION_MODE_EXT,
                vk::DynamicState::EXTRA_PRIMITIVE_OVERESTIMATION_SIZE_EXT,
            ]);
        }
        let mut modules = modules(code);
        let stages = stages(&mut modules);
        let none = Attachments::default();
        let attachments = match part {
            Part::Targets(attachments) => attachments,
            _ => &none,
        };
        let mut rendering = vk::PipelineRenderingCreateInfo::default()
            .color_attachment_formats(&attachments.colors[..attachments.color_count])
            .depth_attachment_format(attachments.depth)
            .stencil_attachment_format(attachments.stencil);
        let mut library = vk::GraphicsPipelineLibraryCreateInfoEXT::default().flags(part.flags());
        let flags = self.library_flags(code, vk::PipelineCreateFlags2KHR::LIBRARY);
        let mut flags = vk::PipelineCreateFlags2CreateInfoKHR::default()
            .flags(vk::PipelineCreateFlags2KHR::from_raw(flags));
        let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic);
        let vertices = vk::PipelineVertexInputStateCreateInfo::default();
        let assembly = vk::PipelineInputAssemblyStateCreateInfo::default()
            .topology(vk::PrimitiveTopology::TRIANGLE_LIST);
        let tessellation =
            vk::PipelineTessellationStateCreateInfo::default().patch_control_points(1);
        let viewport = vk::PipelineViewportStateCreateInfo::default();
        let raster = vk::PipelineRasterizationStateCreateInfo::default().line_width(1.0);
        let samples = vk::PipelineMultisampleStateCreateInfo::default()
            .rasterization_samples(vk::SampleCountFlags::TYPE_1);
        let depth = vk::PipelineDepthStencilStateCreateInfo::default();
        let blend = vk::PipelineColorBlendStateCreateInfo {
            attachment_count: attachments.color_count as u32,
            ..vk::PipelineColorBlendStateCreateInfo::default()
        };
        let information = vk::GraphicsPipelineCreateInfo::default()
            .dynamic_state(&dynamic)
            .layout(self.descriptors.graphics)
            .push_next(&mut library)
            .push_next(&mut rendering)
            .push_next(&mut flags);
        let information = match part {
            Part::Vertices => information
                .vertex_input_state(&vertices)
                .input_assembly_state(&assembly),
            Part::Shapes => information
                .stages(&stages)
                .viewport_state(&viewport)
                .rasterization_state(&raster)
                .tessellation_state(&tessellation),
            Part::Pixels => information
                .stages(&stages)
                .multisample_state(&samples)
                .depth_stencil_state(&depth),
            Part::Targets(_) => information
                .multisample_state(&samples)
                .color_blend_state(&blend),
        };
        self.create_with(information, code)
    }

    fn create_with(
        &self,
        information: impl PipelineInformation,
        code: Code<'_>,
    ) -> Result<vk::Pipeline, Error> {
        let made = match code {
            Code::Kept(_, binary) => information.create_from(self, binary),
            Code::Spirv(_) => information.create(self),
        };
        Ok(made.map_err(|(_, error)| error)?[0])
    }

    pub(crate) fn link(&self, parts: &[vk::Pipeline]) -> Result<vk::Pipeline, Error> {
        let mut libraries = vk::PipelineLibraryCreateInfoKHR::default().libraries(parts);
        let mut flags = vk::PipelineCreateFlags2CreateInfoKHR::default()
            .flags(vk::PipelineCreateFlags2KHR::DESCRIPTOR_BUFFER_EXT);
        let information = vk::GraphicsPipelineCreateInfo::default()
            .layout(self.descriptors.graphics)
            .push_next(&mut libraries)
            .push_next(&mut flags);
        self.create_with(information, Code::Spirv(&[]))
    }

    pub(crate) fn computation(&self, code: Code<'_>) -> Result<vk::Pipeline, Error> {
        let mut modules = modules(code);
        let stage = stages(&mut modules).remove(0);
        let flags = self.library_flags(code, vk::PipelineCreateFlags2KHR::empty());
        let mut flags = vk::PipelineCreateFlags2CreateInfoKHR::default()
            .flags(vk::PipelineCreateFlags2KHR::from_raw(flags));
        let information = vk::ComputePipelineCreateInfo::default()
            .stage(stage)
            .layout(self.descriptors.compute)
            .push_next(&mut flags);
        self.create_with(information, code)
    }
}
