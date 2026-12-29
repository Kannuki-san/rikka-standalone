use std::sync::atomic::Ordering::Relaxed;

use rikka_nt_abi::NtStatus;
use rikka_vulkan::vk;

use super::hazards::Phase;
use super::resource::{Resource, Texture, dimension};
use crate::driver::fields::{Address, Request, requests};
use crate::gpu::{Descriptor, Device, Error, Format, ImagePart, LateView, Numbers, Plane};

requests! {
    CreateView {
        resource: Address,
        format: u32,
        dimension: u32,
        words: [u32; 4],
    }
    CreateDepthView {
        resource: Address,
        format: u32,
        dimension: u32,
        flags: u32,
        words: [u32; 3],
    }
}

#[derive(Clone, Copy, Debug)]
pub(in crate::driver) struct Range {
    pub(in crate::driver) offset: u64,
    pub(in crate::driver) len: u64,
    pub(in crate::driver) format: vk::Format,
}

#[derive(Debug)]
pub(in crate::driver) enum Seen {
    Buffer(Range),
    Image {
        view: Box<LateView>,
        descriptor: Descriptor,
        cleared: Option<(ImagePart, vk::Format)>,
    },
}

#[derive(Debug)]
pub(in crate::driver) struct ShaderView {
    pub(in crate::driver) resource: &'static Resource,
    pub(in crate::driver) seen: Seen,
    pub(in crate::driver) counter: Option<crate::gpu::Buffer>,
}

#[derive(Debug)]
pub(in crate::driver) struct TargetView {
    pub(in crate::driver) resource: &'static Resource,
    pub(in crate::driver) view: vk::ImageView,
    pub(in crate::driver) extent: vk::Extent2D,
    pub(in crate::driver) layer_count: u32,
    pub(in crate::driver) samples: vk::SampleCountFlags,
    pub(in crate::driver) aspects: vk::ImageAspectFlags,
    pub(in crate::driver) numbers: Numbers,
    pub(in crate::driver) format: vk::Format,
}

impl TargetView {
    pub(super) fn phase(&self) -> Phase {
        if self.aspects.contains(vk::ImageAspectFlags::COLOR) {
            Phase::Colors
        } else {
            Phase::Depths
        }
    }
}

pub(super) fn part(
    resource: &Resource,
    subresource: u32,
    format: vk::Format,
    usage: vk::ImageUsageFlags,
) -> Result<Seeing, Error> {
    let texture = resource
        .texture()
        .ok_or(Error::Call(vk::Result::ERROR_FEATURE_NOT_PRESENT))?;
    let (level, layer) = texture.place(subresource);
    let shape = Shape {
        kind: vk::ImageViewType::TYPE_2D_ARRAY,
        level,
        levels: 1,
        layer,
        layers: 1,
    };
    Ok(Seeing {
        shape,
        format,
        aspects: vk::ImageAspectFlags::COLOR,
        components: vk::ComponentMapping::default(),
        usage,
    })
}

const IS_RAW: u32 = 1;

fn is_buffer(kind: u32) -> bool {
    matches!(kind, dimension::BUFFER | dimension::RAW_BUFFER)
}

fn range(asked: &CreateView, stride: u32) -> Range {
    let [first, count, ..] = asked.words;
    let is_raw = asked.dimension == dimension::RAW_BUFFER && asked.words[2] & IS_RAW != 0;
    let format = Format::color(asked.format);
    let (len, format) = match format {
        _ if is_raw => (4, vk::Format::UNDEFINED),
        Some(format) => (format.len, format.raw),
        None => (stride.max(4), vk::Format::UNDEFINED),
    };
    Range {
        offset: u64::from(first) * u64::from(len),
        len: u64::from(count) * u64::from(len),
        format,
    }
}

#[derive(Clone, Copy, Debug)]
pub(in crate::driver) struct Shape {
    pub(in crate::driver) kind: vk::ImageViewType,
    pub(in crate::driver) level: u32,
    pub(in crate::driver) levels: u32,
    pub(in crate::driver) layer: u32,
    pub(in crate::driver) layers: u32,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Seeing {
    pub(super) shape: Shape,
    pub(super) format: vk::Format,
    pub(super) aspects: vk::ImageAspectFlags,
    pub(super) components: vk::ComponentMapping,
    pub(super) usage: vk::ImageUsageFlags,
}

impl Seeing {
    pub(super) fn described(
        &self,
        resource: &Resource,
    ) -> Result<vk::ImageViewCreateInfo<'static>, Error> {
        let image = resource
            .image()
            .ok_or(Error::Call(vk::Result::ERROR_FEATURE_NOT_PRESENT))?;
        let shape = &self.shape;
        Ok(vk::ImageViewCreateInfo::default()
            .image(image)
            .view_type(shape.kind)
            .format(self.format)
            .components(self.components)
            .subresource_range(
                vk::ImageSubresourceRange::default()
                    .aspect_mask(self.aspects)
                    .base_mip_level(shape.level)
                    .level_count(shape.levels)
                    .base_array_layer(shape.layer)
                    .layer_count(shape.layers),
            ))
    }

    pub(super) fn view(
        &self,
        device: &Device,
        resource: &Resource,
    ) -> Result<vk::ImageView, Error> {
        let mut only = vk::ImageViewUsageCreateInfo::default().usage(self.usage);
        let information = self.described(resource)?.push_next(&mut only);
        Ok(unsafe { device.raw.create_image_view(&information)? })
    }

    fn descriptor(&self, device: &Device, resource: &Resource) -> Result<Descriptor, Error> {
        let mut only = vk::ImageViewUsageCreateInfo::default().usage(self.usage);
        let information = self.described(resource)?.push_next(&mut only);
        let kind = if self.usage == vk::ImageUsageFlags::STORAGE {
            vk::DescriptorType::STORAGE_IMAGE
        } else {
            vk::DescriptorType::SAMPLED_IMAGE
        };
        Ok(device.heaps.image(kind, &information))
    }
}

impl Texture {
    fn plane(&self, view: Format) -> (vk::ImageAspectFlags, Plane) {
        let plane = self.format.plane_seen(view);
        let aspects = plane.aspect.unwrap_or_else(|| self.format.aspects());
        (aspects, plane)
    }
}

impl ShaderView {
    fn over_buffer(resource: &'static Resource, range: Range) -> Self {
        Self {
            resource,
            seen: Seen::Buffer(range),
            counter: None,
        }
    }

    pub(in crate::driver) fn reading(
        device: &Device,
        resource: &'static Resource,
        asked: &CreateView,
        stride: u32,
    ) -> Result<Self, Error> {
        if is_buffer(asked.dimension) {
            return Ok(Self::over_buffer(resource, range(asked, stride)));
        }
        let texture = resource.texture().ok_or(Error::NoGpu)?;
        let [a, b, c, d] = asked.words;
        let is_array = texture.layer_count > 1;
        let shape = match asked.dimension {
            dimension::SPACE => Shape {
                kind: vk::ImageViewType::TYPE_3D,
                level: a,
                levels: b,
                layer: 0,
                layers: 1,
            },
            dimension::CUBE => Shape {
                kind: if d > 1 {
                    vk::ImageViewType::CUBE_ARRAY
                } else {
                    vk::ImageViewType::CUBE
                },
                level: a,
                levels: b,
                layer: c,
                layers: d.max(1).saturating_mul(6),
            },
            kind => Shape {
                kind: match (kind == dimension::LINE, is_array) {
                    (true, false) => vk::ImageViewType::TYPE_1D,
                    (true, true) => vk::ImageViewType::TYPE_1D_ARRAY,
                    (false, false) => vk::ImageViewType::TYPE_2D,
                    (false, true) => vk::ImageViewType::TYPE_2D_ARRAY,
                },
                level: a,
                levels: c,
                layer: b,
                layers: d,
            },
        };
        let (format, aspects) = if texture.is_depth {
            (texture.format.raw, Format::aspect_of_view(asked.format))
        } else {
            let format = Format::color(asked.format).unwrap_or(texture.format);
            (format.raw, texture.plane(format).0)
        };
        let shape = Shape {
            levels: shape.levels.min(texture.level_count - shape.level),
            layers: shape.layers.min(texture.layer_count - shape.layer),
            ..shape
        };
        let components = Format::components(asked.format);
        Self::over_image(device, resource, &shape, (format, aspects), components)
    }

    pub(in crate::driver) fn over_image(
        device: &Device,
        resource: &'static Resource,
        shape: &Shape,
        (format, aspects): (vk::Format, vk::ImageAspectFlags),
        components: vk::ComponentMapping,
    ) -> Result<Self, Error> {
        let usage = vk::ImageUsageFlags::SAMPLED;
        let seen = Seeing {
            shape: *shape,
            format,
            aspects,
            components,
            usage,
        };
        let view = Box::new(LateView::new(seen.described(resource)?, seen.usage));
        let descriptor = seen.descriptor(device, resource)?;
        Ok(Self {
            resource,
            seen: Seen::Image {
                view,
                descriptor,
                cleared: None,
            },
            counter: None,
        })
    }

    pub(in crate::driver) fn changing(
        device: &Device,
        resource: &'static Resource,
        asked: &CreateView,
        stride: u32,
    ) -> Result<Self, Error> {
        const HAS_COUNTER: u32 = 2 | 4;
        if is_buffer(asked.dimension) {
            let as_raw = CreateView {
                dimension: dimension::RAW_BUFFER,
                ..*asked
            };
            let mut view = Self::over_buffer(resource, range(&as_raw, stride));
            if asked.words[2] & HAS_COUNTER != 0 {
                view.counter = Some(crate::gpu::Buffer::new(
                    device,
                    4,
                    vk::BufferUsageFlags2::STORAGE_BUFFER
                        | vk::BufferUsageFlags2::TRANSFER_DST
                        | vk::BufferUsageFlags2::TRANSFER_SRC,
                    rikka_vulkan_memory::Placement::Device,
                )?);
            }
            return Ok(view);
        }
        let texture = resource.texture().ok_or(Error::NoGpu)?;
        let is_array = texture.layer_count > 1;
        let [level, layer, layers, _] = asked.words;
        let shape = Shape {
            kind: match (asked.dimension, is_array) {
                (dimension::SPACE, _) => vk::ImageViewType::TYPE_3D,
                (dimension::LINE, false) => vk::ImageViewType::TYPE_1D,
                (dimension::LINE, true) => vk::ImageViewType::TYPE_1D_ARRAY,
                (_, false) => vk::ImageViewType::TYPE_2D,
                (_, true) => vk::ImageViewType::TYPE_2D_ARRAY,
            },
            level,
            levels: 1,
            layer: if asked.dimension == dimension::SPACE {
                0
            } else {
                layer
            },
            layers: if asked.dimension == dimension::SPACE {
                1
            } else {
                layers.min(texture.layer_count - layer)
            },
        };
        let format = Format::color(asked.format).unwrap_or(texture.format);
        let (aspects, extent) = (texture.plane(format).0, texture.level_extent(shape.level));
        let extent = texture.plane(format).1.extent(extent);
        let format = format.raw;
        let seen = Seeing {
            shape,
            format,
            aspects,
            components: vk::ComponentMapping::default(),
            usage: vk::ImageUsageFlags::STORAGE,
        };
        let view = Box::new(LateView::new(seen.described(resource)?, seen.usage));
        let descriptor = seen.descriptor(device, resource)?;
        let part = ImagePart {
            image: resource.image().ok_or(Error::NoGpu)?,
            format: texture.format.raw,
            range: vk::ImageSubresourceRange {
                aspect_mask: aspects,
                base_mip_level: shape.level,
                level_count: shape.levels,
                base_array_layer: shape.layer,
                layer_count: shape.layers,
            },
            extent,
        };
        Ok(Self {
            resource,
            seen: Seen::Image {
                view,
                descriptor,
                cleared: Some((part, format)),
            },
            counter: None,
        })
    }

    pub(in crate::driver) fn destroy(self, device: &Device) {
        if let Seen::Image { view, .. } = self.seen {
            view.destroy(device);
        }
        if let Some(counter) = self.counter {
            counter.destroy(device);
        }
    }
}

impl TargetView {
    pub(in crate::driver) fn new(
        device: &Device,
        resource: &'static Resource,
        number: u32,
        kind: u32,
        [level, layer, layers]: [u32; 3],
    ) -> Result<Self, Error> {
        let texture = resource.texture().ok_or(Error::NoGpu)?;
        let format = if texture.is_depth {
            texture.format
        } else {
            Format::color(number).unwrap_or(texture.format)
        };
        let extent = texture.level_extent(level);
        let room = if kind == dimension::SPACE {
            extent.depth
        } else {
            texture.layer_count
        };
        let shape = Shape {
            kind: vk::ImageViewType::TYPE_2D_ARRAY,
            level,
            levels: 1,
            layer,
            layers: layers.min(room - layer),
        };
        Self::of_part(device, resource, format, shape)
    }

    pub(in crate::driver) fn of_part(
        device: &Device,
        resource: &'static Resource,
        format: Format,
        shape: Shape,
    ) -> Result<Self, Error> {
        let texture = resource.texture().ok_or(Error::NoGpu)?;
        let (aspects, plane) = texture.plane(format);
        let extent = plane.extent(texture.level_extent(shape.level));
        let format = format.raw;
        let usage = if texture.is_depth {
            vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT
        } else {
            vk::ImageUsageFlags::COLOR_ATTACHMENT
        };
        resource.can_be_target.store(true, Relaxed);
        Ok(Self {
            view: Seeing {
                shape,
                format,
                aspects,
                components: vk::ComponentMapping::default(),
                usage,
            }
            .view(device, resource)?,
            resource,
            extent: vk::Extent2D {
                width: extent.width,
                height: extent.height,
            },
            layer_count: shape.layers,
            samples: texture.samples,
            aspects,
            numbers: Numbers::of(format),
            format,
        })
    }

    pub(in crate::driver) fn destroy(self, device: &Device) {
        unsafe { device.raw.destroy_image_view(self.view) };
    }
}

pub(in crate::driver) fn read_view(request: Request<CreateView>) -> Result<CreateView, NtStatus> {
    request.read()
}
