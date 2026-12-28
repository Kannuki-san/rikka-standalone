use std::collections::HashMap;

use ash::vk;
use rikka_sync::Mutex;

use super::heap::{Bytes, Resource, Texture};
use crate::gpu::{Descriptor, Device, Error, Format, ImagePart, Numbers};
use crate::kmt::structures;
use crate::video::{self, Side};

structures! {
    ShaderRequest {
        resource: u64,
        format: u32,
        kind: u32,
        mapping: u32,
        padding: u32,
        words: [u32; 6],
    }
    UnorderedRequest {
        resource: u64,
        format: u32,
        kind: u32,
        counter: u64,
        first: u64,
        count: u32,
        stride: u32,
        counter_offset: u64,
        flags: u32,
        end: u32,
    }
    TargetRequest {
        resource: u64,
        format: u32,
        kind: u32,
        words: [u32; 4],
    }
    DepthRequest {
        resource: u64,
        format: u32,
        kind: u32,
        flags: u32,
        words: [u32; 3],
    }
}

mod dimension {
    pub(super) const BUFFER: u32 = 1;
    pub(super) const LINE: u32 = 2;
    pub(super) const SPACE: u32 = 4;
    pub(super) const CUBE: u32 = 5;
    pub(super) const SCENE: u32 = 6;
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Shown {
    Bytes {
        buffer: vk::Buffer,
        offset: u64,
        len: u64,
        format: vk::Format,
    },
    Image {
        part: ImagePart,
        format: vk::Format,
    },
    Feedback(ImagePart),
}

type ViewKey = (
    vk::ImageViewType,
    vk::Format,
    vk::ImageUsageFlags,
    [u32; 5],
    [vk::ComponentSwizzle; 4],
);

#[derive(Debug, Default)]
pub(super) struct Views(Mutex<HashMap<ViewKey, vk::ImageView>>);

impl Views {
    fn get_or_make(
        &self,
        key: ViewKey,
        make: impl FnOnce() -> Result<vk::ImageView, Error>,
    ) -> Result<vk::ImageView, Error> {
        let mut views = self.0.lock();
        if let Some(known) = views.get(&key) {
            return Ok(*known);
        }
        let made = make()?;
        views.insert(key, made);
        Ok(made)
    }

    pub(super) fn destroy(&self, device: &Device) {
        let views: Vec<_> = self.0.lock().drain().map(|(_, view)| view).collect();
        super::cores::forget(&views);
        for view in views {
            unsafe { device.raw.destroy_image_view(view, None) };
        }
    }
}

#[derive(Debug)]
pub(super) struct Made {
    pub(super) descriptor: Descriptor,
    pub(super) long: Option<Descriptor>,
    pub(super) counter: u64,
    pub(super) start: u32,
    pub(super) len: u32,
    pub(super) shown: Option<Shown>,
}

impl Made {
    fn plain(descriptor: Descriptor) -> Self {
        Self {
            descriptor,
            long: None,
            counter: 0,
            start: 0,
            len: 0,
            shown: None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct TargetView {
    pub(super) view: vk::ImageView,
    pub(super) extent: vk::Extent2D,
    pub(super) layer_count: u32,
    pub(super) aspects: vk::ImageAspectFlags,
    pub(super) numbers: Numbers,
}

const IS_RAW: u32 = 1;

struct Window {
    offset: u64,
    len: u64,
    format: vk::Format,
    is_structured: bool,
}

fn window(first: u64, count: u32, stride: u32, format: u32, is_raw: bool) -> Window {
    let known = Format::color(format).filter(|_| !is_raw && stride == 0);
    let (len, format) = match known {
        Some(format) => (u64::from(format.len), format.raw),
        None if stride > 0 => (stride.into(), vk::Format::UNDEFINED),
        None => (4, vk::Format::UNDEFINED),
    };
    Window {
        offset: first * len,
        len: u64::from(count) * len,
        format,
        is_structured: stride > 0,
    }
}

fn describe_bytes(
    device: &Device,
    bytes: &Bytes,
    window: &Window,
    typed: vk::DescriptorType,
) -> Made {
    let descriptors = &device.descriptors;
    let len = window.len.min(bytes.len.saturating_sub(window.offset));
    let address = bytes.address + window.offset;
    if window.format != vk::Format::UNDEFINED {
        return Made::plain(descriptors.buffer(typed, address, len, window.format));
    }
    let kind = vk::DescriptorType::STORAGE_BUFFER;
    let alignment = device
        .gpu
        .properties
        .limits
        .min_storage_buffer_offset_alignment;
    let before = if window.is_structured {
        address % alignment
    } else {
        0
    };
    let descriptor = descriptors.buffer(kind, address - before, len + before, window.format);
    Made {
        start: (before / 4) as u32,
        len: (len / 4) as u32,
        ..Made::plain(descriptor)
    }
}

#[derive(Clone, Copy, Debug)]
struct Shape {
    kind: vk::ImageViewType,
    level: u32,
    levels: u32,
    layer: u32,
    layers: u32,
    aspects: vk::ImageAspectFlags,
}

impl Shape {
    fn range(self) -> vk::ImageSubresourceRange {
        vk::ImageSubresourceRange::default()
            .aspect_mask(self.aspects)
            .base_mip_level(self.level)
            .level_count(self.levels)
            .base_array_layer(self.layer)
            .layer_count(self.layers)
    }
}

fn image_view(
    device: &Device,
    texture: &Texture,
    shape: Shape,
    format: vk::Format,
    components: vk::ComponentMapping,
    usage: vk::ImageUsageFlags,
) -> Result<vk::ImageView, Error> {
    let part = [
        shape.level,
        shape.levels,
        shape.layer,
        shape.layers,
        shape.aspects.as_raw(),
    ];
    let vk::ComponentMapping { r, g, b, a } = components;
    texture
        .views
        .get_or_make((shape.kind, format, usage, part, [r, g, b, a]), || {
            let mut only = vk::ImageViewUsageCreateInfo::default().usage(usage);
            let information = vk::ImageViewCreateInfo::default()
                .image(texture.image)
                .view_type(shape.kind)
                .format(format)
                .components(components)
                .subresource_range(shape.range())
                .push_next(&mut only);
            let view = unsafe { device.raw.create_image_view(&information, None)? };
            super::cores::remember(device, usage, view);
            Ok(view)
        })
}

pub(super) fn part(
    device: &Device,
    texture: &Texture,
    subresource: u32,
    format: vk::Format,
    usage: vk::ImageUsageFlags,
) -> Result<vk::ImageView, Error> {
    let (aspects, level, layer) = texture.part(subresource);
    let shape = Shape {
        kind: vk::ImageViewType::TYPE_2D_ARRAY,
        level,
        levels: 1,
        layer,
        layers: 1,
        aspects,
    };
    let components = vk::ComponentMapping::default();
    image_view(device, texture, shape, format, components, usage)
}

pub(super) fn rates(device: &Device, texture: &Texture) -> Result<vk::ImageView, Error> {
    let shape = Shape {
        kind: vk::ImageViewType::TYPE_2D,
        level: 0,
        levels: 1,
        layer: 0,
        layers: 1,
        aspects: vk::ImageAspectFlags::COLOR,
    };
    image_view(
        device,
        texture,
        shape,
        texture.format.raw,
        vk::ComponentMapping::default(),
        vk::ImageUsageFlags::FRAGMENT_SHADING_RATE_ATTACHMENT_KHR,
    )
}

fn components(mapping: u32, format: u32) -> vk::ComponentMapping {
    use vk::ComponentSwizzle as S;
    let own = |part: S, plain: S| if part == S::IDENTITY { plain } else { part };
    let format = Format::components(format);
    let known = [
        own(format.r, S::R),
        own(format.g, S::G),
        own(format.b, S::B),
        own(format.a, S::A),
        S::ZERO,
        S::ONE,
    ];
    let pick = |place: u32| {
        let number = (mapping >> (3 * place) & 7) as usize;
        known.get(number).copied().unwrap_or(S::ZERO)
    };
    vk::ComponentMapping {
        r: pick(0),
        g: pick(1),
        b: pick(2),
        a: pick(3),
    }
}

fn view_format(texture: &Texture, number: u32, plane: u32) -> (vk::Format, vk::ImageAspectFlags) {
    let aspects = texture.format.aspects();
    if aspects.contains(vk::ImageAspectFlags::DEPTH) {
        let aspect =
            if Format::aspect_of_view(number) == vk::ImageAspectFlags::STENCIL || plane == 1 {
                vk::ImageAspectFlags::STENCIL
            } else {
                vk::ImageAspectFlags::DEPTH
            };
        return (texture.format.raw, aspect);
    }
    let format = Format::color(number).map_or(texture.format.raw, |known| known.raw);
    let part = texture.plane(plane).and_then(|plane| plane.aspect);
    (format, part.unwrap_or(aspects))
}

pub(super) fn reading(
    device: &Device,
    resource: Option<&'static Resource>,
    asked: &ShaderRequest,
) -> Result<Made, Error> {
    let descriptors = &device.descriptors;
    let texels = vk::DescriptorType::UNIFORM_TEXEL_BUFFER;
    if asked.kind == dimension::BUFFER {
        let [first_low, first_high, count, stride, flags, _] = asked.words;
        let first = u64::from(first_high) << 32 | u64::from(first_low);
        let is_raw = flags & IS_RAW != 0;
        let window = window(first, count, stride, asked.format, is_raw);
        return Ok(match resource.and_then(Resource::bytes) {
            Some(bytes) => describe_bytes(device, bytes, &window, texels),
            None if window.format == vk::Format::UNDEFINED => {
                Made::plain(*descriptors.nothing(vk::DescriptorType::STORAGE_BUFFER))
            }
            None => Made::plain(*descriptors.nothing(texels)),
        });
    }
    if asked.kind == dimension::SCENE {
        let [low, high, ..] = asked.words;
        let nothing = *descriptors.nothing(vk::DescriptorType::STORAGE_BUFFER);
        return Ok(Made {
            counter: u64::from(high) << 32 | u64::from(low),
            ..Made::plain(nothing)
        });
    }
    let kind = vk::DescriptorType::SAMPLED_IMAGE;
    let Some(texture) = resource.and_then(Resource::texture) else {
        return Ok(Made::plain(*descriptors.nothing(kind)));
    };
    let is_array = texture.layer_count > 1;
    let [a, b, c, d, plane, _] = asked.words;
    let (view, level, levels, layer, layers, plane) = match asked.kind {
        dimension::SPACE => (vk::ImageViewType::TYPE_3D, a, b, 0, 1, 0),
        dimension::CUBE if d > 1 => (
            vk::ImageViewType::CUBE_ARRAY,
            a,
            b,
            c,
            d.min(texture.layer_count / 6) * 6,
            0,
        ),
        dimension::CUBE => (vk::ImageViewType::CUBE, a, b, c, 6, 0),
        dimension::LINE if is_array => (vk::ImageViewType::TYPE_1D_ARRAY, a, c, b, d, 0),
        dimension::LINE => (vk::ImageViewType::TYPE_1D, a, c, b, d, 0),
        _ if is_array => (vk::ImageViewType::TYPE_2D_ARRAY, a, c, b, d, plane),
        _ => (vk::ImageViewType::TYPE_2D, a, c, b, d, plane),
    };
    let (format, aspects) = view_format(texture, asked.format, plane);
    let shape = Shape {
        kind: view,
        level,
        levels: levels.min(texture.level_count.saturating_sub(level)),
        layer,
        layers: layers.min(texture.layer_count.saturating_sub(layer)),
        aspects,
    };
    let components = components(asked.mapping, asked.format);
    let usage = vk::ImageUsageFlags::SAMPLED;
    let view = image_view(device, texture, shape, format, components, usage)?;
    Ok(Made::plain(descriptors.image(kind, view)))
}

pub(super) fn feedback(device: &Device, resource: &'static Resource) -> Result<Made, Error> {
    let kind = vk::DescriptorType::STORAGE_IMAGE;
    let known = resource
        .texture()
        .and_then(|texture| Some((texture, texture.feedback?)));
    let Some((texture, feedback)) = known else {
        return Ok(Made::plain(*device.descriptors.nothing(kind)));
    };
    let shape = Shape {
        kind: if texture.layer_count > 1 {
            vk::ImageViewType::TYPE_2D_ARRAY
        } else {
            vk::ImageViewType::TYPE_2D
        },
        level: 0,
        levels: 1,
        layer: 0,
        layers: texture.layer_count,
        aspects: vk::ImageAspectFlags::COLOR,
    };
    let view = image_view(
        device,
        texture,
        shape,
        texture.format.raw,
        vk::ComponentMapping::default(),
        vk::ImageUsageFlags::STORAGE,
    )?;
    let [across, down] = feedback.region_bits();
    Ok(Made {
        start: across,
        len: down,
        shown: Some(Shown::Feedback(ImagePart {
            image: texture.image,
            format: texture.format.raw,
            range: shape.range(),
            extent: texture.extent,
        })),
        ..Made::plain(device.descriptors.image(kind, view))
    })
}

fn has_long_form(device: &Device, format: vk::Format) -> bool {
    format == vk::Format::R32G32_UINT && device.abilities.has_image_long_atomics
}

pub(super) fn changing(
    device: &Device,
    resource: Option<&'static Resource>,
    asked: &UnorderedRequest,
) -> Result<Made, Error> {
    let descriptors = &device.descriptors;
    let texels = vk::DescriptorType::STORAGE_TEXEL_BUFFER;
    if asked.kind == dimension::BUFFER {
        let is_raw = asked.flags & IS_RAW != 0;
        let window = window(asked.first, asked.count, asked.stride, asked.format, is_raw);
        let Some(bytes) = resource.and_then(Resource::bytes) else {
            let kind = if window.format == vk::Format::UNDEFINED {
                vk::DescriptorType::STORAGE_BUFFER
            } else {
                texels
            };
            return Ok(Made::plain(*descriptors.nothing(kind)));
        };
        let mut made = describe_bytes(device, bytes, &window, texels);
        if has_long_form(device, window.format) {
            let long = Window {
                format: vk::Format::R64_UINT,
                ..window
            };
            made.long = Some(describe_bytes(device, bytes, &long, texels).descriptor);
        }
        made.counter = super::descriptor::resource_of(asked.counter)
            .and_then(Resource::bytes)
            .map_or(0, |bytes| bytes.address + asked.counter_offset);
        made.shown = Some(Shown::Bytes {
            buffer: bytes.buffer,
            offset: bytes.offset + window.offset,
            len: window.len.min(bytes.len.saturating_sub(window.offset)),
            format: window.format,
        });
        return Ok(made);
    }
    let kind = vk::DescriptorType::STORAGE_IMAGE;
    let Some(texture) = resource.and_then(Resource::texture) else {
        return Ok(Made::plain(*descriptors.nothing(kind)));
    };
    let is_array = texture.layer_count > 1;
    let words = [
        asked.counter as u32,
        (asked.counter >> 32) as u32,
        asked.first as u32,
    ];
    let [level, layer, layers] = words;
    let (view, layer, layers) = match asked.kind {
        dimension::SPACE => (vk::ImageViewType::TYPE_3D, 0, 1),
        dimension::LINE if is_array => (vk::ImageViewType::TYPE_1D_ARRAY, layer, layers),
        dimension::LINE => (vk::ImageViewType::TYPE_1D, layer, layers),
        _ if is_array => (vk::ImageViewType::TYPE_2D_ARRAY, layer, layers),
        _ => (vk::ImageViewType::TYPE_2D, layer, layers),
    };
    let plane = if asked.kind == dimension::SPACE {
        0
    } else {
        (asked.first >> 32) as u32
    };
    let (format, aspects) = view_format(texture, asked.format, plane);
    let shape = Shape {
        kind: view,
        level,
        levels: 1,
        layer,
        layers: layers.min(texture.layer_count.saturating_sub(layer)),
        aspects,
    };
    let plain = vk::ComponentMapping::default();
    let usage = vk::ImageUsageFlags::STORAGE;
    let view = image_view(device, texture, shape, format, plain, usage)?;
    let long = has_long_form(device, format).then(|| {
        let format = vk::Format::R64_UINT;
        let view = image_view(device, texture, shape, format, plain, usage)?;
        Ok::<_, Error>(descriptors.image(kind, view))
    });
    Ok(Made {
        long: long.transpose()?,
        shown: Some(Shown::Image {
            part: ImagePart {
                image: texture.image,
                format: texture.format.raw,
                range: shape.range(),
                extent: texture.level_extent(level),
            },
            format,
        }),
        ..Made::plain(descriptors.image(kind, view))
    })
}

pub(super) fn picture(
    device: &Device,
    texture: &Texture,
    part: u32,
    usage: vk::ImageUsageFlags,
) -> Result<Side, Error> {
    const NOT_KNOWN: Error = Error::Call(vk::Result::ERROR_FORMAT_NOT_SUPPORTED);
    let format = video::Format::from_number(texture.number).ok_or(NOT_KNOWN)?;
    let (_, level, layer) = texture.part(part);
    let extent = texture.level_extent(level);
    let size = [extent.width * texture.texels_across(), extent.height];
    Side::over(format, size, |part| {
        let shape = Shape {
            kind: vk::ImageViewType::TYPE_2D,
            level,
            levels: 1,
            layer,
            layers: 1,
            aspects: part.aspect,
        };
        let plain = vk::ComponentMapping::default();
        image_view(device, texture, shape, part.format, plain, usage)
    })
}

impl TargetView {
    pub(super) fn new(
        device: &Device,
        texture: &Texture,
        number: u32,
        [level, layer, layers, plane]: [u32; 4],
        kind: u32,
    ) -> Result<Self, Error> {
        let aspects = texture.format.aspects();
        let is_depth = aspects.contains(vk::ImageAspectFlags::DEPTH);
        let (format, seen, usage) = if is_depth {
            let usage = vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT;
            (texture.format.raw, aspects, usage)
        } else {
            let (format, seen) = view_format(texture, number, plane);
            (format, seen, vk::ImageUsageFlags::COLOR_ATTACHMENT)
        };
        let extent = texture.plane_extent(level, plane);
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
            layers: layers.min(room.saturating_sub(layer)),
            aspects: seen,
        };
        let plain = vk::ComponentMapping::default();
        Ok(Self {
            view: image_view(device, texture, shape, format, plain, usage)?,
            extent: vk::Extent2D {
                width: extent.width,
                height: extent.height,
            },
            layer_count: shape.layers,
            aspects,
            numbers: Numbers::of(format),
        })
    }
}
