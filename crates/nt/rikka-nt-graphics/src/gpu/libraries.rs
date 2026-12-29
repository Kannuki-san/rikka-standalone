use rikka_vulkan::vk;

use super::binaries::Opened;
use super::kept::PipelineInformation;
use super::{Device, Error, LinkedShader, Mappings};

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

#[derive(Clone, Copy, Debug)]
pub(crate) struct StageCode<'a> {
    pub(crate) stage: vk::ShaderStageFlags,
    pub(crate) words: &'a [u32],
    pub(crate) mappings: &'a Mappings,
}

#[derive(Clone, Copy)]
pub(crate) struct Code<'a> {
    pub(crate) stages: &'a [StageCode<'a>],
    pub(crate) kept: Option<&'a Opened<'a>>,
}

impl<'a> Code<'a> {
    pub(crate) const NONE: Self = Self {
        stages: &[],
        kept: None,
    };

    fn linked(self) -> Vec<LinkedShader<'a>> {
        { self.stages.iter() }
            .map(|code| match self.kept {
                Some(_) => LinkedShader::kept(code.mappings),
                None => LinkedShader::new(code.words, code.mappings),
            })
            .collect()
    }
}

impl Device {
    fn library_flags(
        &self,
        code: Code<'_>,
        more: vk::PipelineCreateFlags2,
    ) -> vk::PipelineCreateFlags2 {
        let captures = code.kept.is_none() && !code.stages.is_empty();
        let captured =
            vk::PipelineCreateFlags2::CAPTURE_DATA_KHR.when(captures && self.binaries.is_some());
        vk::PipelineCreateFlags2::DESCRIPTOR_HEAP_EXT | more | captured
    }

    pub(crate) fn library(&self, part: Part<'_>, code: Code<'_>) -> Result<vk::Pipeline, Error> {
        let mut dynamic = DYNAMIC.to_vec();
        if self.abilities.has_conservative_raster {
            dynamic.extend([
                vk::DynamicState::CONSERVATIVE_RASTERIZATION_MODE_EXT,
                vk::DynamicState::EXTRA_PRIMITIVE_OVERESTIMATION_SIZE_EXT,
            ]);
        }
        let mut shaders = code.linked();
        let stages: Vec<_> = { code.stages.iter().zip(&mut shaders) }
            .map(|(code, shader)| shader.stage(code.stage))
            .collect();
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
        let flags = self.library_flags(code, vk::PipelineCreateFlags2::LIBRARY_KHR);
        let mut flags = vk::PipelineCreateFlags2CreateInfo::default().flags(flags);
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
        let made = match code.kept {
            Some(binary) => information.create_from(self, binary),
            None => information.create(self),
        };
        Ok(made?)
    }

    pub(crate) fn link(&self, parts: &[vk::Pipeline]) -> Result<vk::Pipeline, Error> {
        let mut libraries = vk::PipelineLibraryCreateInfoKHR::default().libraries(parts);
        let mut flags = vk::PipelineCreateFlags2CreateInfo::default()
            .flags(vk::PipelineCreateFlags2::DESCRIPTOR_HEAP_EXT);
        let information = vk::GraphicsPipelineCreateInfo::default()
            .push_next(&mut libraries)
            .push_next(&mut flags);
        self.create_with(information, Code::NONE)
    }

    pub(crate) fn computation(&self, code: Code<'_>) -> Result<vk::Pipeline, Error> {
        let mut shader = code.linked().into_iter().next().ok_or(Error::NoGpu)?;
        let stage = shader.stage(vk::ShaderStageFlags::COMPUTE);
        let flags = self.library_flags(code, vk::PipelineCreateFlags2::empty());
        let mut flags = vk::PipelineCreateFlags2CreateInfo::default().flags(flags);
        let information = vk::ComputePipelineCreateInfo::default()
            .stage(stage)
            .push_next(&mut flags);
        self.create_with(information, code)
    }
}
