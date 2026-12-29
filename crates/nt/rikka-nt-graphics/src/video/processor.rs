use std::collections::HashMap;
use std::sync::OnceLock;

use rikka_nt_video::{Conversion, Placement};
use rikka_sync::Mutex;
use rikka_vulkan::vk;

use super::format::part::{BLUE, CHROMA, RED, UYVY, YUYV};
use super::format::{Format, Part};
use crate::gpu::{
    Device, Error, HeapRoom, LateView, Mappings, SamplerKey, ScreenPipeline, full_area,
};

const MOST_PARTS: usize = 3;
pub(crate) const IMAGES_OF_SIDE: usize = MOST_PARTS;

#[derive(Debug)]
pub(crate) struct Side {
    pub(crate) format: Format,
    pub(crate) size: [u32; 2],
    parts: Vec<LateView>,
}

impl Side {
    pub(crate) fn new(
        image: vk::Image,
        format: Format,
        size: [u32; 2],
        (level, layer): (u32, u32),
    ) -> Self {
        let see = |part: &Part| {
            let described = vk::ImageViewCreateInfo::default()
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
                );
            LateView::new(described, vk::ImageUsageFlags::COLOR_ATTACHMENT)
        };
        Self::of(format, size, format.parts().iter().map(see).collect())
    }

    pub(crate) fn of(format: Format, size: [u32; 2], parts: Vec<LateView>) -> Self {
        Self {
            format,
            size,
            parts,
        }
    }

    pub(crate) fn destroy(&self, device: &Device) {
        for part in &self.parts {
            part.destroy(device);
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
    mappings: Mappings,
    pipelines: Mutex<HashMap<(vk::Format, Mix), vk::Pipeline>>,
}

const PUSH_WORDS: usize = size_of::<Push>() / size_of::<u32>();

pub(crate) fn sources<'a>(layers: &[Layer<'a>]) -> Vec<&'a Side> {
    let mut sides: Vec<&Side> = Vec::new();
    for layer in layers {
        if !sides.iter().any(|side| std::ptr::eq(*side, layer.from)) {
            sides.push(layer.from);
        }
    }
    sides
}

pub(crate) fn image_count(layers: &[Layer<'_>]) -> usize {
    sources(layers).len() * MOST_PARTS
}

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
        let samplers = [(0, SamplerKey::at_edge(true))];
        Ok(Self {
            mappings: device
                .heaps
                .image_mappings(&samplers, 1, size_of::<Push>())?,
            pipelines: Mutex::default(),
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
        let formats = [format];
        let asked = ScreenPipeline {
            shaders: [&nt_kernels::VIDEO_VERT, &nt_kernels::VIDEO_FRAG],
            topology: vk::PrimitiveTopology::TRIANGLE_LIST,
            blending: &over,
            depth: vk::PipelineDepthStencilStateCreateInfo::default(),
            rendering: vk::PipelineRenderingCreateInfo::default()
                .color_attachment_formats(&formats),
        };
        let pipeline = device.screen_pipeline(&asked, &self.mappings)?;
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
        room: &HeapRoom,
    ) -> Result<(), Error> {
        let raw = &device.raw;
        let sides = sources(layers);
        let images: Vec<_> = { sides.iter() }
            .flat_map(|side| {
                let part = |index| side.parts.get(index).unwrap_or(&side.parts[0]);
                (0..MOST_PARTS).map(move |index| part(index).described())
            })
            .collect();
        let first = device.heaps.show(device, commands, room, &images);
        for (part, seen) in to.format.parts().iter().zip(&to.parts) {
            let extent = extent_of(to.size, part.steps);
            let attachments = [vk::RenderingAttachmentInfo::default()
                .image_view(seen.get(device)?)
                .image_layout(vk::ImageLayout::GENERAL)
                .load_op(vk::AttachmentLoadOp::LOAD)
                .store_op(vk::AttachmentStoreOp::STORE)];
            let area = full_area(extent);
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
                let side = sides
                    .iter()
                    .position(|side| std::ptr::eq(*side, layer.from));
                let from = first + (side.unwrap_or_default() * MOST_PARTS) as u32;
                draw(device, commands, (pipeline, clip), from, &push);
            }
            unsafe { raw.cmd_end_rendering(commands) };
        }
        Ok(())
    }
}

fn draw(
    device: &Device,
    commands: vk::CommandBuffer,
    (pipeline, clip): (vk::Pipeline, vk::Rect2D),
    from: u32,
    push: &Push,
) {
    const CORNERS: u32 = 3;
    let raw = &device.raw;
    device.heaps.push_all(commands, push);
    device.heaps.push(commands, PUSH_WORDS, &[from]);
    unsafe {
        raw.cmd_bind_pipeline(commands, vk::PipelineBindPoint::GRAPHICS, pipeline);
        raw.cmd_set_scissor(commands, 0, &[clip]);
        raw.cmd_draw(commands, CORNERS, 1, 0, 0);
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
