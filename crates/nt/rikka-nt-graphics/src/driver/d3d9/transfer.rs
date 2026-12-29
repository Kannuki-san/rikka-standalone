use std::sync::atomic::Ordering;

use rikka_nt_abi::NtStatus;
use rikka_nt_kernel::subsystem::copy_out;
use rikka_nt_video::Tuning;
use rikka_vulkan::vk;

use super::device::{DeviceState, Owner, answer, unreadable};
use super::handle::find;
use super::picture::{Place, Shown};
use super::result;
use super::state::color_of;
use super::surface::Surface;
use crate::driver::area_of;
use crate::driver::fields::Fields;
use crate::driver::immediate::context::Clear;
use crate::driver::immediate::copy::{Area, Staged, write_mapped};
use crate::driver::immediate::resource::{Contained, Contents, Resource};
use crate::driver::immediate::stretch::{self, Stretch};
use crate::gpu::Error;

#[derive(Clone, Copy, Debug)]
struct Side {
    surface: &'static Surface,
    part: u32,
    area: Area,
}

fn flat([left, top, right, bottom]: [i32; 4]) -> Area {
    Area {
        left,
        top,
        front: 0,
        right,
        bottom,
        back: 1,
    }
}

impl Side {
    fn edges(&self) -> [i32; 4] {
        let Area {
            left,
            top,
            right,
            bottom,
            ..
        } = self.area;
        [left, top, right, bottom]
    }

    fn contents(&self) -> Option<Contents> {
        let memory = self.surface.memory.as_ref()?;
        let from = memory.get(self.part as usize)?.memory;
        let format = self.surface.plain_format()?;
        let corner = self.area.offset();
        let into = corner.z as u64 * u64::from(from.slice_len)
            + (corner.y as u32 / format.block) as u64 * u64::from(from.row_len)
            + (format.stored_width(corner.x as u32) / format.block * format.len) as u64;
        Some(Contents {
            data: from.data + into,
            ..from
        })
    }
}

impl DeviceState {
    fn copy_same(&'static self, to: Side, from: Side) -> Result<(), Error> {
        if from.area.is_empty() {
            return Ok(());
        }
        match (to.surface.resource, from.surface.resource) {
            (Some(target), None) => {
                let Some(contents) = from.contents() else {
                    return Ok(());
                };
                to.surface.change();
                let part = to.surface.subresource(to.part);
                let (device, uploads, area) = (self.device, &self.uploads, Some(to.area));
                let read = self.post(move |pipeline| {
                    match Staged::new(device, uploads, target, part, area, contents)? {
                        Some(staged) => pipeline.context.apply(&staged),
                        None => Ok(()),
                    }
                });
                from.surface.read.store(read, Ordering::Relaxed);
                Ok(())
            }
            (Some(target), Some(source)) => {
                to.surface.change();
                let corner = to.area.offset();
                let corner = [corner.x, corner.y, corner.z].map(|side| side as u32);
                let (to_part, from_part) = (
                    to.surface.subresource(to.part),
                    from.surface.subresource(from.part),
                );
                self.post(move |pipeline| {
                    pipeline.context.copy_region(
                        target,
                        to_part,
                        corner,
                        source,
                        from_part,
                        Some(from.area),
                    )
                });
                Ok(())
            }
            (None, Some(source)) => self.read_back(to, from, source),
            (None, None) => Ok(()),
        }
    }

    fn read_back(&self, to: Side, from: Side, source: &'static Resource) -> Result<(), Error> {
        let (Some(contents), Some(texture), Some(storage)) = (
            to.contents(),
            from.surface.texture(),
            from.surface.linear(self.device),
        ) else {
            return Ok(());
        };
        let part = from.surface.subresource(from.part);
        let place = storage.latest();
        let area = from.area;
        self.post(move |pipeline| {
            pipeline
                .context
                .download_linear(source, part, Some(area), place)
        });
        self.recorder.settled().context.settle(source, true)?;
        let at = texture.placement(part);
        let format = &texture.format;
        let (corner, extent) = (area.offset(), area.extent());
        let (row_len, row_count) = format.rows(extent.width, extent.height);
        let mapped = place.mapped().ok_or(Error::NoGpu)? + at.offset;
        for slice in 0..extent.depth {
            for row in 0..row_count {
                let source = u64::from(corner.z as u32 + slice) * u64::from(at.slice_len)
                    + u64::from(corner.y as u32 / format.block + row) * u64::from(at.row_len)
                    + u64::from(corner.x as u32 / format.block * format.len);
                let target = u64::from(slice) * u64::from(contents.slice_len)
                    + u64::from(row) * u64::from(contents.row_len);
                let bytes = unsafe {
                    std::slice::from_raw_parts((mapped + source) as *const u8, row_len as usize)
                };
                copy_out(contents.data + target, bytes).map_err(unreadable)?;
            }
        }
        Ok(())
    }

    fn fill(
        &self,
        surface: &'static Surface,
        part: u32,
        area: [i32; 4],
        value: vk::ClearValue,
    ) -> Result<(), Error> {
        let target = surface
            .target(self.device, part, false)
            .ok_or(Error::Call(vk::Result::ERROR_FEATURE_NOT_PRESENT))?;
        surface.change();
        let clear = Clear {
            target,
            value,
            aspects: target.aspects,
        };
        self.post(move |pipeline| pipeline.context.clear_parts(clear, &[area_of(area)]));
        Ok(())
    }
}

type Pair = (&'static Surface, &'static Surface);

fn pair(asked: &mut Fields) -> Result<Pair, NtStatus> {
    let (to, from) = (asked.pointer()?, asked.pointer()?);
    let known = |handle: u64| find::<Surface>(handle).ok_or(NtStatus::INVALID_HANDLE);
    Ok((known(to)?, known(from)?))
}

fn serve<T>(
    owner: Owner,
    request: u64,
    read: impl FnOnce(&mut Fields) -> Result<T, NtStatus>,
    serve: impl FnOnce(&'static DeviceState, T) -> Result<(), Error>,
) -> u32 {
    let Some(state) = owner.get() else {
        return result::INVALID_ARGUMENT;
    };
    match read(&mut Fields::new(request)) {
        Ok(asked) => answer(serve(state, asked)),
        Err(status) => {
            tracing::warn!(%status, "unreadable copy");
            result::INVALID_ARGUMENT
        }
    }
}

fn first_level(from: &Surface, to: &Surface) -> u32 {
    (0..from.level_count())
        .find(|level| from.level_extent(*level) == to.extent)
        .unwrap_or(0)
}

fn copy_levels(
    state: &'static DeviceState,
    (to, from): Pair,
    face: u32,
    corner: [i32; 3],
    area: Area,
) -> Result<(), Error> {
    let skipped = first_level(from, to);
    let block = to.plain_format().map_or(1, |format| format.block) as i32;
    for level in 0..to.level_count().min(from.level_count() - skipped) {
        let from_level = level + skipped;
        let (from_extent, to_extent) = (from.level_extent(from_level), to.level_extent(level));
        let shrunk = |side: i32, by: u32| side >> by;
        let grown = |side: i32, by: u32| (side + (1 << by) - 1) >> by;
        let whole = |side: i32| side / block * block;
        let up = |side: i32, most: u32| ((side + block - 1) / block * block).min(most as i32);
        let source = Area {
            left: whole(shrunk(area.left, from_level)),
            top: whole(shrunk(area.top, from_level)),
            front: shrunk(area.front, from_level),
            right: up(grown(area.right, from_level), from_extent.width),
            bottom: up(grown(area.bottom, from_level), from_extent.height),
            back: grown(area.back, from_level).min(from_extent.depth as i32),
        };
        let [x, y] = [corner[0], corner[1]].map(|side| whole(shrunk(side, level)));
        let z = shrunk(corner[2], level);
        let extent = source.extent();
        let target = Area {
            left: x,
            top: y,
            front: z,
            right: (x + extent.width as i32).min(to_extent.width as i32),
            bottom: (y + extent.height as i32).min(to_extent.height as i32),
            back: (z + extent.depth as i32).min(to_extent.depth as i32),
        };
        let fitting = target.extent();
        let source = Area {
            right: source.left + fitting.width as i32,
            bottom: source.top + fitting.height as i32,
            back: source.front + fitting.depth as i32,
            ..source
        };
        let side = |surface: &'static Surface, level: u32, area: Area| Side {
            surface,
            part: face * surface.level_count() + level,
            area,
        };
        state.copy_same(side(to, level, target), side(from, from_level, source))?;
    }
    Ok(())
}

pub(super) fn copy_texture(owner: Owner, request: u64) -> u32 {
    let read = |asked: &mut Fields| {
        let pair = pair(asked)?;
        let face = asked.word()?;
        let [x, y] = asked.words()?.map(|side| side as i32);
        let area = flat(asked.words()?.map(|side| side as i32));
        Ok((pair, face, [x, y, 0], area))
    };
    serve(owner, request, read, |state, (pair, face, corner, area)| {
        copy_levels(state, pair, face, corner, area)
    })
}

pub(super) fn copy_volume(owner: Owner, request: u64) -> u32 {
    let read = |asked: &mut Fields| {
        let pair = pair(asked)?;
        let corner = asked.words()?.map(|side| side as i32);
        let [left, top, right, bottom, front, back] = asked.words()?.map(|side| side as i32);
        let area = Area {
            left,
            top,
            front,
            right,
            bottom,
            back,
        };
        Ok((pair, corner, area))
    };
    serve(owner, request, read, |state, (pair, corner, area)| {
        copy_levels(state, pair, 0, corner, area)
    })
}

pub(super) fn copy_buffer(owner: Owner, request: u64) -> u32 {
    let read = |asked: &mut Fields| {
        let pair = pair(asked)?;
        Ok((pair, asked.words::<3>()?))
    };
    serve(
        owner,
        request,
        read,
        |state, ((to, from), [start, first, len])| {
            let Some(target) = to.resource else {
                return Ok(());
            };
            let byte_area = move |start: u32| Area {
                left: start as i32,
                right: (start + len) as i32,
                ..flat([0, 0, 0, 1])
            };
            let (Some(memory), Contained::Buffer(storage)) = (&from.memory, &target.contained)
            else {
                let Some(source) = from.resource else {
                    return Ok(());
                };
                state.post(move |pipeline| {
                    let area = Some(byte_area(first));
                    pipeline
                        .context
                        .copy_region(target, 0, [start, 0, 0], source, 0, area)
                });
                return Ok(());
            };
            let data = memory[0].memory.data + u64::from(first);
            let is_whole = start == 0 && u64::from(len) >= target.len;
            if is_whole {
                let place = state.renew_buffer(target, storage)?;
                let mapped = place.mapped().ok_or(Error::NoGpu)?;
                return write_mapped(mapped, data, target.len);
            }
            let contents = Contents {
                data,
                row_len: len,
                slice_len: len,
            };
            let area = Some(byte_area(start));
            let staged = Staged::new(state.device, &state.uploads, target, 0, area, contents)?;
            if let Some(staged) = staged {
                state.post(move |pipeline| pipeline.context.apply(&staged));
            }
            Ok(())
        },
    )
}

pub(super) fn copy(owner: Owner, request: u64) -> u32 {
    const LINEAR: u32 = 1 << 1;
    const MIRRORS_ACROSS: u32 = 1 << 4;
    const MIRRORS_DOWN: u32 = 1 << 5;
    let read = |asked: &mut Fields| {
        let mut side = || {
            let surface = find(asked.pointer()?).ok_or(NtStatus::INVALID_HANDLE)?;
            Ok::<_, NtStatus>(Side {
                surface,
                part: asked.word()?,
                area: flat(asked.words()?.map(|side| side as i32)),
            })
        };
        let (from, to) = (side()?, side()?);
        let [_, flags] = asked.words()?;
        Ok((to, from, flags))
    };
    serve(owner, request, read, |state, (to, from, flags)| {
        let format = |side: &Side| side.surface.plain_format().map(|format| format.raw);
        let samples = |side: &Side| {
            let texture = side.surface.texture();
            texture.map_or(vk::SampleCountFlags::TYPE_1, |texture| texture.samples)
        };
        let mirrors = [flags & MIRRORS_ACROSS != 0, flags & MIRRORS_DOWN != 0];
        let is_same = format(&to) == format(&from)
            && samples(&to) == samples(&from)
            && to.area.extent() == from.area.extent()
            && mirrors == [false; 2];
        if is_same || to.surface.memory.is_some() || from.surface.memory.is_some() {
            return state.copy_same(to, from);
        }
        let is_depth = from
            .surface
            .format
            .is_some_and(super::formats::LegacyFormat::is_depth);
        if to.surface.is_yuv() || from.surface.is_yuv() {
            let place = |side: &Side| Place {
                surface: side.surface,
                part: side.part,
                space: side.surface.usual_space(),
            };
            let shown = Shown {
                from: place(&from),
                source: from.edges(),
                target: to.edges(),
                mirrors,
                opacity: 1.0,
                is_over: false,
                field: None,
                tuning: Tuning::default(),
            };
            return state.show(place(&to), to.edges(), None, &[shown]);
        }
        let how = Stretch {
            filter: if flags & LINEAR != 0 && !is_depth {
                vk::Filter::LINEAR
            } else {
                vk::Filter::NEAREST
            },
            mirrors,
        };
        to.surface.change();
        let side = |side: &Side| {
            Some(stretch::Side {
                resource: side.surface.resource?,
                part: side.surface.subresource(side.part),
                area: side.area,
            })
        };
        if let (Some(to), Some(from)) = (side(&to), side(&from)) {
            state.post(move |pipeline| pipeline.context.stretch(to, from, how));
        }
        Ok(())
    })
}

fn read_fill(asked: &mut Fields) -> Result<(&'static Surface, u32, [i32; 4], u32), NtStatus> {
    let surface = find(asked.pointer()?).ok_or(NtStatus::INVALID_HANDLE)?;
    let part = asked.word()?;
    let area = asked.words()?.map(|side| side as i32);
    Ok((surface, part, area, asked.word()?))
}

pub(super) fn fill_color(owner: Owner, request: u64) -> u32 {
    serve(owner, request, read_fill, |state, fill| {
        let (surface, part, area, color) = fill;
        if surface.is_yuv() {
            let [red, blue, bright, alpha] =
                color.to_le_bytes().map(|part| f32::from(part) / 255.0);
            let to = Place {
                surface,
                part,
                space: surface.usual_space(),
            };
            return state.show(to, area, Some([bright, blue, red, alpha]), &[]);
        }
        let color = vk::ClearColorValue {
            float32: color_of(color),
        };
        state.fill(surface, part, area, vk::ClearValue { color })
    })
}

pub(super) fn fill_depth(owner: Owner, request: u64) -> u32 {
    serve(owner, request, read_fill, |state, fill| {
        const MOST: f32 = 0xff_ffff as f32;
        const HALF: f32 = 0xffff as f32;
        const STENCIL_BITS: u32 = 8;
        let (surface, part, area, value) = fill;
        let format = surface.plain_format().map(|format| format.raw);
        let depth_stencil = match format {
            Some(vk::Format::D16_UNORM) => vk::ClearDepthStencilValue {
                depth: (value & 0xffff) as f32 / HALF,
                stencil: 0,
            },
            Some(vk::Format::D32_SFLOAT) => vk::ClearDepthStencilValue {
                depth: f32::from_bits(value),
                stencil: 0,
            },
            _ => vk::ClearDepthStencilValue {
                depth: (value >> STENCIL_BITS) as f32 / MOST,
                stencil: value & 0xff,
            },
        };
        state.fill(surface, part, area, vk::ClearValue { depth_stencil })
    })
}

pub(super) fn make_levels(owner: Owner, request: u64) -> u32 {
    let read =
        |asked: &mut Fields| find::<Surface>(asked.pointer()?).ok_or(NtStatus::INVALID_HANDLE);
    serve(owner, request, read, |state, surface| {
        let (Some(resource), Some(texture)) = (surface.resource, surface.texture()) else {
            return Ok(());
        };
        surface.change();
        let range = vk::ImageSubresourceRange {
            aspect_mask: texture.format.aspects(),
            base_mip_level: 0,
            level_count: texture.level_count,
            base_array_layer: 0,
            layer_count: texture.layer_count,
        };
        state.post(move |pipeline| pipeline.context.make_levels(resource, range));
        Ok(())
    })
}
