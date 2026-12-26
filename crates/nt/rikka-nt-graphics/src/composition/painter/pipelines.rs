use ash::vk;

use super::super::picture::Blend;
use super::raw::Push;
use crate::gpu::{Device, Error, words};
use crate::swapchain::IMAGE_FORMAT;

pub(super) const SAMPLERS: u32 = 2;
pub(super) const MOST_IMAGES: u32 = 4096;

#[derive(Debug)]
pub(super) struct Pipelines {
    pub(super) layout: vk::PipelineLayout,
    pub(super) set_layout: vk::DescriptorSetLayout,
    over: vk::Pipeline,
    invert: vk::Pipeline,
    least: vk::Pipeline,
    pub(super) filter: vk::Pipeline,
}

pub(super) const STAGES: vk::ShaderStageFlags = vk::ShaderStageFlags::from_raw(
    vk::ShaderStageFlags::VERTEX.as_raw() | vk::ShaderStageFlags::FRAGMENT.as_raw(),
);

impl Pipelines {
    pub(super) fn new(device: &Device) -> Result<Self, Error> {
        let raw = &device.raw;
        let samplers = [vk::Filter::LINEAR, vk::Filter::NEAREST].map(|filter| {
            let edge = vk::SamplerAddressMode::CLAMP_TO_EDGE;
            let information = vk::SamplerCreateInfo::default()
                .mag_filter(filter)
                .min_filter(filter)
                .address_mode_u(edge)
                .address_mode_v(edge)
                .address_mode_w(edge);
            unsafe { raw.create_sampler(&information, None) }
        });
        let samplers = [samplers[0]?, samplers[1]?];
        let bindings = [
            vk::DescriptorSetLayoutBinding::default()
                .binding(0)
                .descriptor_type(vk::DescriptorType::SAMPLER)
                .stage_flags(vk::ShaderStageFlags::FRAGMENT)
                .immutable_samplers(&samplers),
            vk::DescriptorSetLayoutBinding::default()
                .binding(1)
                .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                .descriptor_count(MOST_IMAGES)
                .stage_flags(vk::ShaderStageFlags::FRAGMENT),
        ];
        let flags = [
            vk::DescriptorBindingFlags::empty(),
            vk::DescriptorBindingFlags::VARIABLE_DESCRIPTOR_COUNT,
        ];
        let mut flags =
            vk::DescriptorSetLayoutBindingFlagsCreateInfo::default().binding_flags(&flags);
        let information = vk::DescriptorSetLayoutCreateInfo::default()
            .bindings(&bindings)
            .push_next(&mut flags);
        let set_layout = unsafe { raw.create_descriptor_set_layout(&information, None)? };
        let sets = [set_layout];
        let ranges = [vk::PushConstantRange::default()
            .stage_flags(STAGES)
            .size(size_of::<Push>() as u32)];
        let information = vk::PipelineLayoutCreateInfo::default()
            .set_layouts(&sets)
            .push_constant_ranges(&ranges);
        let layout = unsafe { raw.create_pipeline_layout(&information, None)? };
        let compose = [
            nt_kernels::COMPOSE_VERT.spirv,
            nt_kernels::COMPOSE_FRAG.spirv,
        ];
        let filter = [nt_kernels::FILTER_VERT.spirv, nt_kernels::FILTER_FRAG.spirv];
        Ok(Self {
            layout,
            set_layout,
            over: pipeline(device, layout, compose, Some(Blend::Over))?,
            invert: pipeline(device, layout, compose, Some(Blend::Invert))?,
            least: pipeline(device, layout, compose, Some(Blend::Least))?,
            filter: pipeline(device, layout, filter, None)?,
        })
    }

    pub(super) fn blending(&self, blend: Blend) -> vk::Pipeline {
        match blend {
            Blend::Over => self.over,
            Blend::Invert => self.invert,
            Blend::Least => self.least,
        }
    }
}

fn blending(blend: Option<Blend>) -> vk::PipelineColorBlendAttachmentState {
    let all = vk::PipelineColorBlendAttachmentState::default()
        .blend_enable(blend.is_some())
        .src_alpha_blend_factor(vk::BlendFactor::ONE)
        .dst_alpha_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
        .color_write_mask(vk::ColorComponentFlags::RGBA);
    match blend {
        None | Some(Blend::Over) => all
            .src_color_blend_factor(vk::BlendFactor::ONE)
            .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA),
        Some(Blend::Invert) => all
            .src_color_blend_factor(vk::BlendFactor::ONE_MINUS_DST_COLOR)
            .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_COLOR),
        Some(Blend::Least) => all
            .color_blend_op(vk::BlendOp::MIN)
            .src_color_blend_factor(vk::BlendFactor::ONE)
            .dst_color_blend_factor(vk::BlendFactor::ONE),
    }
}

fn pipeline(
    device: &Device,
    layout: vk::PipelineLayout,
    shaders: [&[u8]; 2],
    blend: Option<Blend>,
) -> Result<vk::Pipeline, Error> {
    let raw = &device.raw;
    let module = |spirv: &[u8]| {
        let words = words(spirv);
        let information = vk::ShaderModuleCreateInfo::default().code(&words);
        unsafe { raw.create_shader_module(&information, None) }
    };
    let modules = [module(shaders[0])?, module(shaders[1])?];
    let stages = [
        (vk::ShaderStageFlags::VERTEX, modules[0]),
        (vk::ShaderStageFlags::FRAGMENT, modules[1]),
    ]
    .map(|(stage, module)| {
        vk::PipelineShaderStageCreateInfo::default()
            .stage(stage)
            .module(module)
            .name(c"main")
    });
    let vertices = vk::PipelineVertexInputStateCreateInfo::default();
    let assembly = vk::PipelineInputAssemblyStateCreateInfo::default()
        .topology(vk::PrimitiveTopology::TRIANGLE_STRIP);
    let viewports = vk::PipelineViewportStateCreateInfo::default()
        .viewport_count(1)
        .scissor_count(1);
    let raster = vk::PipelineRasterizationStateCreateInfo::default().line_width(1.0);
    let samples = vk::PipelineMultisampleStateCreateInfo::default()
        .rasterization_samples(vk::SampleCountFlags::TYPE_1);
    let attachments = [blending(blend)];
    let blend = vk::PipelineColorBlendStateCreateInfo::default().attachments(&attachments);
    let states = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
    let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&states);
    let formats = [IMAGE_FORMAT];
    let mut rendering =
        vk::PipelineRenderingCreateInfo::default().color_attachment_formats(&formats);
    let information = [vk::GraphicsPipelineCreateInfo::default()
        .stages(&stages)
        .vertex_input_state(&vertices)
        .input_assembly_state(&assembly)
        .viewport_state(&viewports)
        .rasterization_state(&raster)
        .multisample_state(&samples)
        .color_blend_state(&blend)
        .dynamic_state(&dynamic)
        .layout(layout)
        .push_next(&mut rendering)];
    let cache = vk::PipelineCache::null();
    let made = unsafe { raw.create_graphics_pipelines(cache, &information, None) };
    for module in modules {
        unsafe { raw.destroy_shader_module(module, None) };
    }
    Ok(made.map_err(|(_, error)| error)?[0])
}
