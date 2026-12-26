use std::collections::HashMap;
use std::sync::OnceLock;

use ash::vk;
use rikka_nt_video::{Conversion, Placement};
use rikka_sync::Mutex;

use super::format::part::{BLUE, CHROMA, RED, UYVY, YUYV};
use super::format::{Format, Part};
use crate::gpu::{Device, Error};

const MOST_PARTS: usize = 3;

#[derive(Debug)]
pub(crate) struct Side {
    pub(crate) format: Format,
    pub(crate) size: [u32; 2],
    views: Vec<vk::ImageView>,
}

impl Side {
    pub(crate) fn new(
        device: &Device,
        image: vk::Image,
        format: Format,
        size: [u32; 2],
        (level, layer): (u32, u32),
        usage: vk::ImageUsageFlags,
    ) -> Result<Self, Error> {
        let mut views = Vec::new();
        for part in format.parts() {
            let mut only = vk::ImageViewUsageCreateInfo::default().usage(usage);
            let information = vk::ImageViewCreateInfo::default()
                .image(image)
                .view_type(vk::ImageViewType::TYPE_2D)
                .format(part.format)
                .subresource_range(
                    vk::ImageSubresourceRange::default()
                        .aspect_mask(part.aspect)
                        .base_mip_level(level)
                        .level_count(1)
                        .base_array_layer(layer)
                        .layer_count(1),
                )
                .push_next(&mut only);
            match unsafe { device.raw.create_image_view(&information, None) } {
                Ok(view) => views.push(view),
                Err(error) => {
                    let made = Self {
                        format,
                        size,
                        views,
                    };
                    made.destroy(device);
                    return Err(error.into());
                }
            }
        }
        Ok(Self {
            format,
            size,
            views,
        })
    }

    pub(crate) fn over(
        format: Format,
        size: [u32; 2],
        view: impl FnMut(&Part) -> Result<vk::ImageView, Error>,
    ) -> Result<Self, Error> {
        let views = format.parts().iter().map(view).collect::<Result<_, _>>()?;
        Ok(Self {
            format,
            size,
            views,
        })
    }

    pub(crate) fn destroy(&self, device: &Device) {
        for view in &self.views {
            unsafe { device.raw.destroy_image_view(*view, None) };
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Blend {
    Replace,
    ReplaceAll,
    Over,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Mix {
    is_over: bool,
    keeps_alpha: bool,
}

impl Mix {
    fn new(blend: Blend, to: Format) -> Self {
        Self {
            is_over: blend == Blend::Over && !to.is_paired(),
            keeps_alpha: blend != Blend::ReplaceAll && to.has_alpha,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Layer<'a> {
    pub(crate) from: &'a Side,
    pub(crate) conversion: Conversion,
    pub(crate) placement: Placement,
    pub(crate) clip: vk::Rect2D,
    pub(crate) blend: Blend,
    pub(crate) opacity: f32,
    pub(crate) has_alpha: bool,
    pub(crate) key: Option<[f32; 2]>,
    pub(crate) field: Option<u32>,
    pub(crate) is_top_left: [bool; 2],
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Background {
    pub(crate) color: [f32; 4],
    pub(crate) area: vk::Rect2D,
}

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
struct Push {
    decode: [[f32; 4]; 3],
    encode: [[f32; 4]; 3],
    light: [[f32; 4]; 3],
    across: [f32; 4],
    down: [f32; 4],
    seen: [f32; 4],
    key: [f32; 4],
    what: [u32; 4],
}

const _: () = assert!(size_of::<Push>() == 224);

pub(crate) struct Processor {
    layout: vk::PipelineLayout,
    descriptors: ash::khr::push_descriptor::Device,
    pipelines: Mutex<HashMap<(vk::Format, Mix), vk::Pipeline>>,
    modules: [vk::ShaderModule; 2],
}

const STAGES: vk::ShaderStageFlags = vk::ShaderStageFlags::FRAGMENT;

fn extent_of([width, height]: [u32; 2], [across, down]: [u32; 2]) -> vk::Extent2D {
    vk::Extent2D {
        width: width.div_ceil(across),
        height: height.div_ceil(down),
    }
}

fn clip_of(clip: vk::Rect2D, [across, down]: [u32; 2]) -> vk::Rect2D {
    let start = |at: i32, step: u32| at / step as i32;
    let end = |at: i32, len: u32, step: u32| (at + len as i32 + step as i32 - 1) / step as i32;
    let (left, top) = (start(clip.offset.x, across), start(clip.offset.y, down));
    let right = end(clip.offset.x, clip.extent.width, across);
    let bottom = end(clip.offset.y, clip.extent.height, down);
    vk::Rect2D {
        offset: vk::Offset2D { x: left, y: top },
        extent: vk::Extent2D {
            width: (right - left).max(0) as u32,
            height: (bottom - top).max(0) as u32,
        },
    }
}

impl Processor {
    pub(crate) fn of(device: &Device) -> Result<&'static Self, Error> {
        static MADE: OnceLock<Option<Processor>> = OnceLock::new();
        MADE.get_or_init(|| {
            Self::new(device)
                .inspect_err(|error| tracing::error!("failed to make video processor: {error}"))
                .ok()
        })
        .as_ref()
        .ok_or(Error::NoGpu)
    }

    fn new(device: &Device) -> Result<Self, Error> {
        let raw = &device.raw;
        let edge = vk::SamplerAddressMode::CLAMP_TO_EDGE;
        let information = vk::SamplerCreateInfo::default()
            .mag_filter(vk::Filter::LINEAR)
            .min_filter(vk::Filter::LINEAR)
            .address_mode_u(edge)
            .address_mode_v(edge)
            .address_mode_w(edge);
        let samplers = [unsafe { raw.create_sampler(&information, None)? }];
        let bindings = [
            vk::DescriptorSetLayoutBinding::default()
                .binding(0)
                .descriptor_type(vk::DescriptorType::SAMPLER)
                .stage_flags(STAGES)
                .immutable_samplers(&samplers),
            vk::DescriptorSetLayoutBinding::default()
                .binding(1)
                .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                .descriptor_count(MOST_PARTS as u32)
                .stage_flags(STAGES),
        ];
        let information = vk::DescriptorSetLayoutCreateInfo::default()
            .flags(vk::DescriptorSetLayoutCreateFlags::PUSH_DESCRIPTOR_KHR)
            .bindings(&bindings);
        let sets = [unsafe { raw.create_descriptor_set_layout(&information, None)? }];
        let ranges = [vk::PushConstantRange::default()
            .stage_flags(STAGES)
            .size(size_of::<Push>() as u32)];
        let information = vk::PipelineLayoutCreateInfo::default()
            .set_layouts(&sets)
            .push_constant_ranges(&ranges);
        Ok(Self {
            layout: unsafe { raw.create_pipeline_layout(&information, None)? },
            descriptors: ash::khr::push_descriptor::Device::new(&device.gpu.instance, raw),
            pipelines: Mutex::default(),
            modules: [
                device.spirv_module(nt_kernels::VIDEO_VERT.spirv)?,
                device.spirv_module(nt_kernels::VIDEO_FRAG.spirv)?,
            ],
        })
    }

    fn pipeline(
        &self,
        device: &Device,
        format: vk::Format,
        mix: Mix,
    ) -> Result<vk::Pipeline, Error> {
        let mut pipelines = self.pipelines.lock();
        if let Some(pipeline) = pipelines.get(&(format, mix)) {
            return Ok(*pipeline);
        }
        let stages = [
            (vk::ShaderStageFlags::VERTEX, self.modules[0]),
            (vk::ShaderStageFlags::FRAGMENT, self.modules[1]),
        ]
        .map(|(stage, module)| {
            vk::PipelineShaderStageCreateInfo::default()
                .stage(stage)
                .module(module)
                .name(c"main")
        });
        let vertices = vk::PipelineVertexInputStateCreateInfo::default();
        let assembly = vk::PipelineInputAssemblyStateCreateInfo::default()
            .topology(vk::PrimitiveTopology::TRIANGLE_LIST);
        let viewports = vk::PipelineViewportStateCreateInfo::default()
            .viewport_count(1)
            .scissor_count(1);
        let raster = vk::PipelineRasterizationStateCreateInfo::default().line_width(1.0);
        let samples = vk::PipelineMultisampleStateCreateInfo::default()
            .rasterization_samples(vk::SampleCountFlags::TYPE_1);
        let mask = if mix.keeps_alpha {
            vk::ColorComponentFlags::R | vk::ColorComponentFlags::G | vk::ColorComponentFlags::B
        } else {
            vk::ColorComponentFlags::RGBA
        };
        let over = [vk::PipelineColorBlendAttachmentState::default()
            .blend_enable(mix.is_over)
            .src_color_blend_factor(vk::BlendFactor::SRC_ALPHA)
            .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
            .src_alpha_blend_factor(vk::BlendFactor::ONE)
            .dst_alpha_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
            .color_write_mask(mask)];
        let blending = vk::PipelineColorBlendStateCreateInfo::default().attachments(&over);
        let states = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
        let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&states);
        let formats = [format];
        let mut rendering =
            vk::PipelineRenderingCreateInfo::default().color_attachment_formats(&formats);
        let information = [vk::GraphicsPipelineCreateInfo::default()
            .stages(&stages)
            .vertex_input_state(&vertices)
            .input_assembly_state(&assembly)
            .viewport_state(&viewports)
            .rasterization_state(&raster)
            .multisample_state(&samples)
            .color_blend_state(&blending)
            .dynamic_state(&dynamic)
            .layout(self.layout)
            .push_next(&mut rendering)];
        let cache = vk::PipelineCache::null();
        let made = unsafe {
            device
                .raw
                .create_graphics_pipelines(cache, &information, None)
        };
        let pipeline = made.map_err(|(_, error)| error)?[0];
        pipelines.insert((format, mix), pipeline);
        Ok(pipeline)
    }

    pub(crate) fn record(
        &self,
        device: &Device,
        commands: vk::CommandBuffer,
        to: &Side,
        background: Option<Background>,
        layers: &[Layer<'_>],
    ) -> Result<(), Error> {
        let raw = &device.raw;
        for (part, view) in to.format.parts().iter().zip(&to.views) {
            let extent = extent_of(to.size, part.steps);
            let attachments = [vk::RenderingAttachmentInfo::default()
                .image_view(*view)
                .image_layout(vk::ImageLayout::GENERAL)
                .load_op(vk::AttachmentLoadOp::LOAD)
                .store_op(vk::AttachmentStoreOp::STORE)];
            let area = vk::Rect2D {
                offset: vk::Offset2D::default(),
                extent,
            };
            let rendering = vk::RenderingInfo::default()
                .render_area(area)
                .layer_count(1)
                .color_attachments(&attachments);
            let viewport = vk::Viewport {
                width: extent.width as f32,
                height: extent.height as f32,
                max_depth: 1.0,
                ..vk::Viewport::default()
            };
            let pipelines = layers
                .iter()
                .map(|layer| self.pipeline(device, part.format, Mix::new(layer.blend, to.format)))
                .collect::<Result<Vec<_>, _>>()?;
            unsafe {
                raw.cmd_begin_rendering(commands, &rendering);
                raw.cmd_set_viewport(commands, 0, &[viewport]);
            }
            if let Some(Background {
                color,
                area: filled,
            }) = background
            {
                let filled = intersection(clip_of(filled, part.steps), area);
                let clears = [vk::ClearAttachment::default()
                    .aspect_mask(vk::ImageAspectFlags::COLOR)
                    .clear_value(vk::ClearValue {
                        color: vk::ClearColorValue {
                            float32: Format::arranged(part, color),
                        },
                    })];
                let rects = [vk::ClearRect::default().rect(filled).layer_count(1)];
                if filled.extent.width > 0 && filled.extent.height > 0 {
                    unsafe { raw.cmd_clear_attachments(commands, &clears, &rects) };
                }
            }
            for (layer, pipeline) in layers.iter().zip(pipelines) {
                let clip = intersection(clip_of(layer.clip, part.steps), area);
                if clip.extent.width == 0 || clip.extent.height == 0 {
                    continue;
                }
                let steps = part.steps;
                let push = layer.push(part.number, steps);
                self.draw(raw, commands, (pipeline, clip), layer.from, &push);
            }
            unsafe { raw.cmd_end_rendering(commands) };
        }
        Ok(())
    }

    fn draw(
        &self,
        raw: &ash::Device,
        commands: vk::CommandBuffer,
        (pipeline, clip): (vk::Pipeline, vk::Rect2D),
        from: &Side,
        push: &Push,
    ) {
        const CORNERS: u32 = 3;
        let graphics = vk::PipelineBindPoint::GRAPHICS;
        let images: Vec<_> = (0..MOST_PARTS)
            .map(|index| {
                let view = from.views.get(index).unwrap_or(&from.views[0]);
                vk::DescriptorImageInfo::default()
                    .image_view(*view)
                    .image_layout(vk::ImageLayout::GENERAL)
            })
            .collect();
        let writes = [vk::WriteDescriptorSet::default()
            .dst_binding(1)
            .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
            .image_info(&images)];
        let push = unsafe {
            std::slice::from_raw_parts(std::ptr::from_ref(push).cast::<u8>(), size_of::<Push>())
        };
        unsafe {
            raw.cmd_bind_pipeline(commands, graphics, pipeline);
            raw.cmd_set_scissor(commands, 0, &[clip]);
            self.descriptors
                .cmd_push_descriptor_set(commands, graphics, self.layout, 0, &writes);
            raw.cmd_push_constants(commands, self.layout, STAGES, 0, push);
            raw.cmd_draw(commands, CORNERS, 1, 0, 0);
        }
    }
}

pub(crate) fn intersection(one: vk::Rect2D, other: vk::Rect2D) -> vk::Rect2D {
    let end = |rect: vk::Rect2D| {
        (
            rect.offset.x + rect.extent.width as i32,
            rect.offset.y + rect.extent.height as i32,
        )
    };
    let (x, y) = (
        one.offset.x.max(other.offset.x),
        one.offset.y.max(other.offset.y),
    );
    let ((a, b), (c, d)) = (end(one), end(other));
    vk::Rect2D {
        offset: vk::Offset2D { x, y },
        extent: vk::Extent2D {
            width: (a.min(c) - x).max(0) as u32,
            height: (b.min(d) - y).max(0) as u32,
        },
    }
}

impl Layer<'_> {
    fn push(&self, part: u32, steps: [u32; 2]) -> Push {
        let conversion = &self.conversion;
        let [[a, b, c], [d, e, f]] = self.placement.way();
        let [across, down] = steps.map(|step| step as f32);
        let is_chroma = matches!(part, CHROMA | BLUE | RED);
        let shared = if is_chroma {
            self.from.format.shared()
        } else {
            [1.0; 2]
        };
        let is_alone = matches!(part, YUYV | UYVY);
        let across = if is_alone { 1.0 } else { across };
        let covered =
            |x: f32, y: f32, shared: f32| ((x * across).abs() + (y * down).abs()) / shared;
        let light = |row: usize, more: f32| {
            let [x, y, z] = conversion.light[row];
            [x, y, z, more]
        };
        const NEVER: [f32; 2] = [2.0, 1.0];
        let [low, high] = self.key.unwrap_or(NEVER);
        let changes = u32::from(conversion.changes_light);
        let curves = conversion.from as u32 | (conversion.to as u32) << 8 | changes << 16;
        let [from_above, to_above] = self
            .is_top_left
            .map(|is_above| f32::from(u8::from(is_above)));
        Push {
            decode: conversion.decode,
            encode: conversion.encode,
            light: [
                light(0, conversion.peak.unwrap_or(0.0)),
                light(1, self.opacity),
                light(2, f32::from(u8::from(self.has_alpha))),
            ],
            across: [a, b, c, covered(a, b, shared[0])],
            down: [d, e, f, covered(d, e, shared[1])],
            seen: self.placement.seen(),
            key: [low, high, to_above * 0.5, from_above * 0.25],
            what: [
                self.from.format.arrangement as u32,
                part,
                curves,
                self.field.map_or(0, |field| field + 1),
            ],
        }
    }
}
