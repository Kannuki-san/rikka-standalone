use rikka_vulkan::vk;
use smallvec::SmallVec;

use super::copy::Area;
use super::resource::{Placement, Texture};
use super::storage::Place;
use crate::gpu::{Layout, Plane, memory_copy, range};

pub(in crate::driver) type Parts<T> = SmallVec<[T; 2]>;

impl Plane {
    fn offset(&self, offset: vk::Offset3D) -> vk::Offset3D {
        vk::Offset3D {
            x: offset.x >> self.shift,
            y: offset.y >> self.shift,
            z: offset.z,
        }
    }

    pub(in crate::driver) fn extent(&self, extent: vk::Extent3D) -> vk::Extent3D {
        let less = |side: u32| side.div_ceil(1 << self.shift);
        vk::Extent3D {
            width: less(extent.width),
            height: less(extent.height),
            depth: extent.depth,
        }
    }

    fn layers(&self, layers: vk::ImageSubresourceLayers) -> vk::ImageSubresourceLayers {
        self.aspect
            .map_or(layers, |aspect| layers.aspect_mask(aspect))
    }
}

impl Texture {
    pub(in crate::driver) fn stored(&self, area: Area) -> Area {
        match self.format.layout {
            Layout::Pairs => Area {
                left: area.left / 2,
                right: (area.right + 1) / 2,
                ..area
            },
            Layout::Whole | Layout::Planes | Layout::ThreePlanes { .. } => area,
        }
    }

    fn plane_start(&self, plane: &Plane, height: u32, row_len: u64) -> u64 {
        if plane.shift == 0 {
            0
        } else {
            let between = u64::from(plane.after) * (row_len >> plane.row_shift);
            u64::from(height) * row_len + between * u64::from(height.div_ceil(1 << plane.shift))
        }
    }

    fn linear_offset(
        &self,
        plane: &Plane,
        (at, height): (Placement, u32),
        place: vk::Offset3D,
    ) -> u64 {
        let place = plane.offset(place);
        let block = u64::from(self.format.block);
        at.offset
            + u64::from(at.slice_len) * place.z as u64
            + self.plane_start(plane, height, at.row_len.into())
            + u64::from(at.row_len >> plane.row_shift) * (place.y as u64 / block)
            + u64::from(plane.len) * (place.x as u64 / block)
    }

    pub(super) fn packed_copies(
        &self,
        subresource: u32,
        area: Area,
        row_len: u32,
    ) -> Parts<vk::BufferImageCopy> {
        let extent = area.extent();
        let block = self.format.block;
        self.format
            .planes()
            .iter()
            .map(|plane| {
                let below = self.plane_start(plane, extent.height, row_len.into());
                let part = plane.extent(extent);
                vk::BufferImageCopy {
                    buffer_offset: below,
                    buffer_row_length: (row_len >> plane.row_shift) / plane.len * block,
                    buffer_image_height: part.height.next_multiple_of(block),
                    image_subresource: plane.layers(self.first_aspect(subresource)),
                    image_offset: plane.offset(area.offset()),
                    image_extent: part,
                }
            })
            .collect()
    }
}

pub(super) fn linear_memory(linear: &Place, texture: &Texture) -> vk::DeviceAddressRangeKHR {
    range(linear.address, texture.linear_len())
}

pub(super) fn linear_copies(
    (texture, subresource): (&Texture, u32),
    layers: vk::ImageSubresourceLayers,
    place: vk::Offset3D,
    linear_place: vk::Offset3D,
    extent: vk::Extent3D,
) -> Parts<vk::BufferImageCopy> {
    let at = texture.placement(subresource);
    let block = texture.format.block;
    let height = texture.level_extent(texture.place(subresource).0).height;
    let rows = at.slice_len / at.row_len.max(1);
    texture
        .format
        .planes()
        .iter()
        .map(|plane| vk::BufferImageCopy {
            buffer_offset: texture.linear_offset(plane, (at, height), linear_place),
            buffer_row_length: (at.row_len >> plane.row_shift) / plane.len * block,
            buffer_image_height: rows * block,
            image_subresource: plane.layers(layers),
            image_offset: plane.offset(place),
            image_extent: plane.extent(extent),
        })
        .collect()
}

pub(super) fn image_copies(
    (source, from_subresource, corner): (&Texture, u32, vk::Offset3D),
    (target, to_subresource, place): (&Texture, u32, vk::Offset3D),
    extent: vk::Extent3D,
) -> Parts<vk::ImageCopy> {
    let (from, to) = (source.format.planes(), target.format.planes());
    from.iter()
        .zip(&to)
        .map(|(from, to)| vk::ImageCopy {
            src_subresource: from.layers(source.layers(from_subresource)),
            src_offset: from.offset(corner),
            dst_subresource: to.layers(target.layers(to_subresource)),
            dst_offset: to.offset(place),
            extent: from.extent(extent),
        })
        .collect()
}

pub(super) fn row_copies(
    (source, from_subresource, corner, from): (&Texture, u32, vk::Offset3D, &Place),
    (target, to_subresource, place, to): (&Texture, u32, vk::Offset3D, &Place),
    extent: vk::Extent3D,
) -> Vec<vk::DeviceMemoryCopyKHR<'static>> {
    let height =
        |texture: &Texture, subresource| texture.level_extent(texture.place(subresource).0).height;
    let from_at = (
        source.placement(from_subresource),
        height(source, from_subresource),
    );
    let to_at = (
        target.placement(to_subresource),
        height(target, to_subresource),
    );
    let block = source.format.block;
    let mut copies = Vec::new();
    for plane in source.format.planes() {
        let part = plane.extent(extent);
        let len = u64::from(part.width.div_ceil(block) * plane.len);
        for depth in 0..part.depth {
            for row in 0..part.height.div_ceil(block) {
                let line = |corner: vk::Offset3D| vk::Offset3D {
                    x: corner.x,
                    y: corner.y + ((row * block) << plane.shift) as i32,
                    z: corner.z + depth as i32,
                };
                copies.push(memory_copy(
                    from.address + source.linear_offset(&plane, from_at, line(corner)),
                    to.address + target.linear_offset(&plane, to_at, line(place)),
                    len,
                ));
            }
        }
    }
    copies
}
