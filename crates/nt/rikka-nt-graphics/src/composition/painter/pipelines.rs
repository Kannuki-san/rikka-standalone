use rikka_spirv::Shader;
use rikka_vulkan::vk;

use super::super::picture::Blend;
use super::raw::Push;
use crate::gpu::{Device, Error, Mappings, SamplerKey, ScreenPipeline};
use crate::swapchain::IMAGE_FORMAT;

pub(super) const MOST_IMAGES: usize = 4096;

#[derive(Debug)]
pub(super) struct Pipelines {
    over: vk::Pipeline,
    invert: vk::Pipeline,
    least: vk::Pipeline,
    pub(super) filter: vk::Pipeline,
}

impl Pipelines {
    pub(super) fn new(device: &Device) -> Result<Self, Error> {
        let samplers = [
            (0, SamplerKey::at_edge(true)),
            (2, SamplerKey::at_edge(false)),
        ];
        let mappings = device
            .heaps
            .image_mappings(&samplers, 1, size_of::<Push>())?;
        let compose = [&nt_kernels::COMPOSE_VERT, &nt_kernels::COMPOSE_FRAG];
        let filter = [&nt_kernels::FILTER_VERT, &nt_kernels::FILTER_FRAG];
        Ok(Self {
            over: pipeline(device, &mappings, compose, Some(Blend::Over))?,
            invert: pipeline(device, &mappings, compose, Some(Blend::Invert))?,
            least: pipeline(device, &mappings, compose, Some(Blend::Least))?,
            filter: pipeline(device, &mappings, filter, None)?,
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
    mappings: &Mappings,
    shaders: [&Shader; 2],
    blend: Option<Blend>,
) -> Result<vk::Pipeline, Error> {
    let formats = [IMAGE_FORMAT];
    let asked = ScreenPipeline {
        shaders,
        topology: vk::PrimitiveTopology::TRIANGLE_STRIP,
        blending: &[blending(blend)],
        depth: vk::PipelineDepthStencilStateCreateInfo::default(),
        rendering: vk::PipelineRenderingCreateInfo::default().color_attachment_formats(&formats),
    };
    device.screen_pipeline(&asked, mappings)
}
