use ash::vk;
use rikka_nt_abi::NtStatus;
use rikka_nt_kernel::subsystem::User;
use rikka_sync::Mutex;

use super::device::Owner;
use super::heap::{Heap, Resource, Texture};
use crate::driver::slot::Slot;
use crate::gpu::{Device, Error};
use crate::kmt::structures;

pub(super) const TILE_LEN: u64 = 0x1_0000;

structures! {
    Corner {
        x: u32,
        y: u32,
        z: u32,
        subresource: u32,
    }
    RegionSize {
        count: u32,
        uses_box: u32,
        width: u32,
        height: u16,
        depth: u16,
    }
}

pub(super) type Memory = Option<(vk::DeviceMemory, u64)>;

pub(super) type Change = (u32, Memory);

#[derive(Clone, Copy, Debug)]
struct Packed {
    first_level: u32,
    tile_count: u32,
    offset: u64,
    stride: u64,
}

#[derive(Debug)]
pub(super) struct Tiling {
    shape: vk::Extent3D,
    levels: Vec<[u32; 3]>,
    packed: Option<Packed>,
    layer_count: u32,
    layer_tiles: u32,
    mapped: Mutex<Vec<Memory>>,
    pub(super) buffer: vk::Buffer,
}

enum Part {
    Whole {
        level: u32,
        layer: u32,
        corner: [u32; 3],
    },
    Packed {
        offset: u64,
    },
}

impl Tiling {
    pub(super) fn of_buffer(buffer: vk::Buffer, len: u64) -> Self {
        let count = len.div_ceil(TILE_LEN) as u32;
        Self {
            shape: vk::Extent3D {
                width: TILE_LEN as u32,
                height: 1,
                depth: 1,
            },
            levels: vec![[count, 1, 1]],
            packed: None,
            layer_count: 1,
            layer_tiles: count,
            mapped: Mutex::new(vec![None; count as usize]),
            buffer,
        }
    }

    pub(super) fn of_texture(device: &Device, texture: &Texture) -> Result<Self, Error> {
        let needed = unsafe {
            device
                .raw
                .get_image_sparse_memory_requirements(texture.image)
        };
        let needed = needed
            .iter()
            .find(|needed| {
                let aspects = needed.format_properties.aspect_mask;
                !aspects.contains(vk::ImageAspectFlags::METADATA)
            })
            .ok_or(Error::Call(vk::Result::ERROR_FORMAT_NOT_SUPPORTED))?;
        let shape = needed.format_properties.image_granularity;
        let first_packed = needed.image_mip_tail_first_lod.min(texture.level_count);
        let levels: Vec<[u32; 3]> = (0..first_packed)
            .map(|level| {
                let extent = texture.level_extent(level);
                [
                    extent.width.div_ceil(shape.width),
                    extent.height.div_ceil(shape.height),
                    extent.depth.div_ceil(shape.depth),
                ]
            })
            .collect();
        let packed = (first_packed < texture.level_count).then(|| Packed {
            first_level: first_packed,
            tile_count: needed.image_mip_tail_size.div_ceil(TILE_LEN) as u32,
            offset: needed.image_mip_tail_offset,
            stride: needed.image_mip_tail_stride,
        });
        let own: u32 = levels.iter().map(|size| size.iter().product::<u32>()).sum();
        let layer_tiles = own + packed.map_or(0, |packed| packed.tile_count);
        let count = layer_tiles * texture.layer_count;
        Ok(Self {
            shape,
            levels,
            packed,
            layer_count: texture.layer_count,
            layer_tiles,
            mapped: Mutex::new(vec![None; count as usize]),
            buffer: vk::Buffer::null(),
        })
    }

    fn tile_count(&self) -> u32 {
        self.layer_tiles * self.layer_count
    }

    fn level_count(&self) -> u32 {
        let packed = self.packed.map(|packed| packed.first_level);
        packed.unwrap_or(self.levels.len() as u32)
    }

    fn level_start(&self, level: u32) -> u32 {
        self.levels[..level as usize]
            .iter()
            .map(|size| size.iter().product::<u32>())
            .sum()
    }

    fn index(&self, corner: &Corner, all_levels: u32) -> u32 {
        let (level, layer) = (
            corner.subresource % all_levels,
            corner.subresource / all_levels,
        );
        let start = layer * self.layer_tiles;
        if level >= self.level_count() {
            return start + self.level_start(self.level_count()) + corner.x;
        }
        let [width, height, _] = self.levels[level as usize];
        start + self.level_start(level) + corner.x + (corner.y + corner.z * height) * width
    }

    fn part(&self, index: u32) -> Part {
        let layer = index / self.layer_tiles;
        let mut left = index % self.layer_tiles;
        for (level, size) in (0u32..).zip(&self.levels) {
            let count: u32 = size.iter().product();
            if left < count {
                let [width, height, _] = *size;
                return Part::Whole {
                    level,
                    layer,
                    corner: [left % width, left / width % height, left / width / height],
                };
            }
            left -= count;
        }
        let packed = self.packed.as_ref();
        let start = packed.map_or(0, |packed| packed.offset + packed.stride * u64::from(layer));
        Part::Packed {
            offset: start + u64::from(left) * TILE_LEN,
        }
    }

    fn region(&self, corner: &Corner, size: Option<&RegionSize>, all_levels: u32) -> Vec<u32> {
        let first = self.index(corner, all_levels);
        let Some(size) = size else {
            return vec![first];
        };
        let last = self.tile_count();
        if size.uses_box == 0 {
            return (first..first.saturating_add(size.count).min(last)).collect();
        }
        let is_array = self.layer_count > 1;
        let mut tiles = Vec::with_capacity(size.count as usize);
        for z in 0..u32::from(size.depth).max(1) {
            for y in 0..u32::from(size.height).max(1) {
                for x in 0..size.width.max(1) {
                    let mut at = *corner;
                    at.x += x;
                    at.y += y;
                    if is_array {
                        at.subresource += z * all_levels;
                    } else {
                        at.z += z;
                    }
                    tiles.push(self.index(&at, all_levels));
                }
            }
        }
        tiles.retain(|tile| *tile < last);
        tiles
    }
}

impl Resource {
    fn all_levels(&self) -> u32 {
        self.texture().map_or(1, |texture| texture.level_count)
    }
}

mod range {
    pub(super) const NOTHING: u32 = 1;
    pub(super) const SKIPS: u32 = 2;
    pub(super) const REPEATS: u32 = 4;
}

pub(super) struct Mapping {
    pub(super) region_count: u32,
    pub(super) corners: User<Corner>,
    pub(super) sizes: User<RegionSize>,
    pub(super) range_count: u32,
    pub(super) flags: User<u32>,
    pub(super) starts: User<u32>,
    pub(super) counts: User<u32>,
}

impl Mapping {
    pub(super) fn changes(
        &self,
        resource: &Resource,
        heap: Option<&Heap>,
    ) -> Result<Vec<Change>, NtStatus> {
        const ALL: RegionSize = RegionSize {
            count: u32::MAX,
            uses_box: 0,
            width: 0,
            height: 0,
            depth: 0,
        };
        let Some(tiling) = &resource.tiling else {
            return Ok(Vec::new());
        };
        let all_levels = resource.all_levels();
        let mut tiles = Vec::new();
        for index in 0..self.region_count as usize {
            let corner = match self.corners.given() {
                Some(corners) => corners.at(index).read()?,
                None => Corner {
                    x: 0,
                    y: 0,
                    z: 0,
                    subresource: 0,
                },
            };
            let size = match (self.sizes.given(), self.corners.given()) {
                (Some(sizes), _) => Some(sizes.at(index).read()?),
                (None, Some(_)) => None,
                (None, None) => Some(ALL),
            };
            tiles.extend(tiling.region(&corner, size.as_ref(), all_levels));
        }
        let base = heap.and_then(|heap| heap.buffer.as_ref()?.memory());
        let mut tiles = tiles.into_iter();
        let mut changes = Vec::new();
        for index in 0..self.range_count as usize {
            let read = |list: User<u32>, otherwise: u32| match list.given() {
                Some(list) => list.at(index).read(),
                None => Ok(otherwise),
            };
            let flags = read(self.flags, 0)?;
            let start = read(self.starts, 0)?;
            let count = read(self.counts, u32::MAX)?;
            for place in 0..count {
                let Some(tile) = tiles.next() else {
                    break;
                };
                if flags & range::SKIPS != 0 {
                    continue;
                }
                let step = if flags & range::REPEATS != 0 {
                    0
                } else {
                    place
                };
                let memory = base
                    .filter(|_| flags & range::NOTHING == 0)
                    .map(|(memory, offset)| (memory, offset + u64::from(start + step) * TILE_LEN));
                changes.push((tile, memory));
            }
        }
        Ok(changes)
    }
}

#[derive(Debug)]
pub(super) struct CopiedMapping {
    from: &'static Resource,
    tiles: Vec<(u32, u32)>,
}

impl CopiedMapping {
    pub(super) fn new(
        to: &Resource,
        to_corner: &Corner,
        from: &'static Resource,
        from_corner: &Corner,
        size: &RegionSize,
    ) -> Option<Self> {
        let to_tiles = to
            .tiling
            .as_ref()?
            .region(to_corner, Some(size), to.all_levels());
        let from_tiles = from
            .tiling
            .as_ref()?
            .region(from_corner, Some(size), from.all_levels());
        Some(Self {
            from,
            tiles: to_tiles.into_iter().zip(from_tiles).collect(),
        })
    }

    pub(super) fn changes(&self) -> Vec<Change> {
        let Some(tiling) = &self.from.tiling else {
            return Vec::new();
        };
        let mapped = tiling.mapped.lock();
        self.tiles
            .iter()
            .map(|(to, from)| (*to, mapped.get(*from as usize).copied().flatten()))
            .collect()
    }
}

#[derive(Debug, Default)]
pub(super) struct Binds {
    pub(super) image: vk::Image,
    pub(super) buffer: vk::Buffer,
    pub(super) texels: Vec<vk::SparseImageMemoryBind>,
    pub(super) bytes: Vec<vk::SparseMemoryBind>,
}

impl Binds {
    pub(super) fn new(resource: &Resource, changes: &[Change]) -> Option<Self> {
        let tiling = resource.tiling.as_ref()?;
        let mut mapped = tiling.mapped.lock();
        let mut binds = Self {
            buffer: tiling.buffer,
            ..Self::default()
        };
        for (tile, memory) in changes {
            if let Some(known) = mapped.get_mut(*tile as usize) {
                *known = *memory;
            }
            let (raw, offset) = memory.unwrap_or_default();
            let Some(texture) = resource.texture() else {
                binds.add_bytes(u64::from(*tile) * TILE_LEN, raw, offset);
                continue;
            };
            binds.image = texture.image;
            match tiling.part(*tile) {
                Part::Packed { offset: at } => binds.add_bytes(at, raw, offset),
                Part::Whole {
                    level,
                    layer,
                    corner: [x, y, z],
                } => {
                    let whole = texture.level_extent(level);
                    let vk::Extent3D {
                        width,
                        height,
                        depth,
                    } = tiling.shape;
                    let [x, y, z] = [x * width, y * height, z * depth];
                    let bind = vk::SparseImageMemoryBind::default()
                        .subresource(vk::ImageSubresource {
                            aspect_mask: texture.aspect(0),
                            mip_level: level,
                            array_layer: layer,
                        })
                        .offset(vk::Offset3D {
                            x: x as i32,
                            y: y as i32,
                            z: z as i32,
                        })
                        .extent(vk::Extent3D {
                            width: width.min(whole.width - x),
                            height: height.min(whole.height - y),
                            depth: depth.min(whole.depth - z),
                        })
                        .memory(raw)
                        .memory_offset(offset);
                    binds.texels.push(bind);
                }
            }
        }
        Some(binds)
    }

    fn add_bytes(&mut self, at: u64, memory: vk::DeviceMemory, offset: u64) {
        if let Some(last) = self.bytes.last_mut()
            && last.memory == memory
            && last.resource_offset + last.size == at
            && (memory == vk::DeviceMemory::null() || last.memory_offset + last.size == offset)
        {
            last.size += TILE_LEN;
            return;
        }
        self.bytes.push(
            vk::SparseMemoryBind::default()
                .resource_offset(at)
                .size(TILE_LEN)
                .memory(memory)
                .memory_offset(offset),
        );
    }
}

pub(super) fn packing(
    _owner: Owner,
    resource: Slot<Resource>,
    levels: User<u32>,
    tiles: User<u32>,
) {
    let found = resource.get().and_then(|resource| {
        let packed = resource.tiling.as_ref()?.packed?;
        Some((
            resource.all_levels() - packed.first_level,
            packed.tile_count,
        ))
    });
    let (level_count, tile_count) = found.unwrap_or_default();
    let _ = levels.write(level_count);
    let _ = tiles.write(tile_count);
}

pub(super) enum Copies {
    Bytes(Vec<vk::BufferCopy2<'static>>),
    Texels(Vec<vk::BufferImageCopy2<'static>>),
}

impl Copies {
    pub(super) fn new(
        resource: &Resource,
        corner: &Corner,
        size: &RegionSize,
        mut bytes_at: u64,
    ) -> Option<Self> {
        let tiling = resource.tiling.as_ref()?;
        let tiles = tiling.region(corner, Some(size), resource.all_levels());
        let Some(texture) = resource.texture() else {
            let copies = tiles
                .into_iter()
                .map(|tile| {
                    let copy = vk::BufferCopy2::default()
                        .src_offset(u64::from(tile) * TILE_LEN)
                        .dst_offset(bytes_at)
                        .size(TILE_LEN);
                    bytes_at += TILE_LEN;
                    copy
                })
                .collect();
            return Some(Self::Bytes(copies));
        };
        let shape = tiling.shape;
        let mut copies = Vec::with_capacity(tiles.len());
        for tile in tiles {
            if let Part::Whole {
                level,
                layer,
                corner: [x, y, z],
            } = tiling.part(tile)
            {
                let whole = texture.level_extent(level);
                let [x, y, z] = [x * shape.width, y * shape.height, z * shape.depth];
                copies.push(
                    vk::BufferImageCopy2::default()
                        .buffer_offset(bytes_at)
                        .buffer_row_length(shape.width)
                        .buffer_image_height(shape.height)
                        .image_subresource(vk::ImageSubresourceLayers {
                            aspect_mask: texture.aspect(0),
                            mip_level: level,
                            base_array_layer: layer,
                            layer_count: 1,
                        })
                        .image_offset(vk::Offset3D {
                            x: x as i32,
                            y: y as i32,
                            z: z as i32,
                        })
                        .image_extent(vk::Extent3D {
                            width: shape.width.min(whole.width - x),
                            height: shape.height.min(whole.height - y),
                            depth: shape.depth.min(whole.depth - z),
                        }),
                );
            }
            bytes_at += TILE_LEN;
        }
        Some(Self::Texels(copies))
    }
}

const _: () = assert!(size_of::<RegionSize>() == 16);
