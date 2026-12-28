use ash::vk;
use rikka_nt_abi::{NtStatus, Plain};
use rikka_nt_kernel::subsystem::copy_in;
use rikka_sync::Mutex;

use super::bound::Dirty;
use super::context::{Context, Garbage};
use super::hazards::{Phase, Use};
use super::planes::{Parts, image_copies, linear_copies, row_copies};
use super::resource::{Contained, Contents, Resource, Texture};
use super::storage::{Place, Storage};
use super::view::{Seen, ShaderView, part};
use crate::gpu::{
    Buffer, ClearValue, Device, Error, Layout, Resolve, Upload, Uploads, Way, Written, scratch_len,
};

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(in crate::driver) struct Area {
    pub(in crate::driver) left: i32,
    pub(in crate::driver) top: i32,
    pub(in crate::driver) front: i32,
    pub(in crate::driver) right: i32,
    pub(in crate::driver) bottom: i32,
    pub(in crate::driver) back: i32,
}

unsafe impl Plain for Area {}

impl Area {
    pub(in crate::driver) fn whole(extent: vk::Extent3D) -> Self {
        Self {
            left: 0,
            top: 0,
            front: 0,
            right: extent.width as i32,
            bottom: extent.height as i32,
            back: extent.depth as i32,
        }
    }

    pub(in crate::driver) fn offset(&self) -> vk::Offset3D {
        vk::Offset3D {
            x: self.left,
            y: self.top,
            z: self.front,
        }
    }

    pub(in crate::driver) fn extent(&self) -> vk::Extent3D {
        vk::Extent3D {
            width: (self.right - self.left).max(0) as u32,
            height: (self.bottom - self.top).max(0) as u32,
            depth: (self.back - self.front).max(0) as u32,
        }
    }

    pub(in crate::driver) fn is_empty(&self) -> bool {
        let extent = self.extent();
        extent.width == 0 || extent.height == 0 || extent.depth == 0
    }
}

const GENERAL: vk::ImageLayout = vk::ImageLayout::GENERAL;

fn unreadable(_: NtStatus) -> Error {
    Error::Call(vk::Result::ERROR_INITIALIZATION_FAILED)
}

fn linear_part(
    resource: &Resource,
    subresource: u32,
    area: Option<Area>,
    linear: &Place,
) -> Option<(vk::Image, Parts<vk::BufferImageCopy>)> {
    let texture = resource.texture()?;
    let image = resource.image()?;
    let level = texture.place(subresource).0;
    let area = area.unwrap_or_else(|| Area::whole(texture.level_extent(level)));
    let layers = texture.first_aspect(subresource);
    let corner = area.offset();
    let part = (linear, texture, subresource);
    let copies = linear_copies(part, layers, corner, corner, area.extent());
    (!area.is_empty()).then_some((image, copies))
}

#[derive(Clone, Debug)]
enum Part {
    Bytes { start: u64, len: u64 },
    Texels(Parts<vk::BufferImageCopy>),
}

#[derive(Debug)]
pub(in crate::driver) struct Staged {
    to: &'static Resource,
    upload: Upload,
    part: Part,
}

struct Rows {
    row_len: u32,
    row_count: u32,
    depth: u32,
    from: Contents,
    to_row_len: u64,
    to_slice_len: u64,
}

impl Rows {
    fn copy_to(&self, to: *mut u8) -> Result<(), Error> {
        for depth in 0..self.depth {
            for row in 0..self.row_count {
                let at = u64::from(depth) * self.to_slice_len + u64::from(row) * self.to_row_len;
                let bytes = unsafe {
                    std::slice::from_raw_parts_mut(to.add(at as usize), self.row_len as usize)
                };
                let source = self.from.data
                    + u64::from(depth) * u64::from(self.from.slice_len)
                    + u64::from(row) * u64::from(self.from.row_len);
                copy_in(source, bytes).map_err(unreadable)?;
            }
        }
        Ok(())
    }
}

pub(in crate::driver) fn bytes_of(to: &Resource, area: Option<Area>) -> (u64, u64) {
    let (start, end) = area.map_or((0, to.len), |area| {
        (area.left.max(0) as u64, area.right.max(0) as u64)
    });
    (start, end.min(to.len).saturating_sub(start))
}

pub(in crate::driver) fn write_mapped(mapped: u64, data: u64, len: u64) -> Result<(), Error> {
    let bytes = unsafe { std::slice::from_raw_parts_mut(mapped as *mut u8, len as usize) };
    copy_in(data, bytes).map_err(unreadable)
}

impl Staged {
    pub(in crate::driver) fn new(
        device: &'static Device,
        uploads: &Mutex<Uploads>,
        to: &'static Resource,
        subresource: u32,
        area: Option<Area>,
        from: Contents,
    ) -> Result<Option<Self>, Error> {
        let Contained::Texture(texture) = &to.contained else {
            let (start, len) = bytes_of(to, area);
            if len == 0 {
                return Ok(None);
            }
            let upload = uploads.lock().take(device, len)?;
            write_mapped(upload.slice.mapped as u64, from.data, len)?;
            let part = Part::Bytes { start, len };
            return Ok(Some(Self { to, upload, part }));
        };
        const ROW_ALIGNMENT: u32 = 16;
        let (level, _) = texture.place(subresource);
        let area = match area {
            Some(area) => texture.stored(area),
            None => Area::whole(texture.level_extent(level)),
        };
        if area.is_empty() {
            return Ok(None);
        }
        let extent = area.extent();
        let format = &texture.format;
        let (row_len, row_count) = format.rows(extent.width, extent.height);
        let (row_len, stored_len) = if let Layout::ThreePlanes { .. } = format.layout {
            (from.row_len, from.row_len)
        } else {
            let alignment = ROW_ALIGNMENT.max(format.len);
            (row_len, row_len.next_multiple_of(alignment))
        };
        let slice_len = u64::from(stored_len) * u64::from(row_count);
        let len = slice_len * u64::from(extent.depth);
        let upload = uploads.lock().take(device, len)?;
        let rows = Rows {
            row_len,
            row_count,
            depth: extent.depth,
            from,
            to_row_len: stored_len.into(),
            to_slice_len: slice_len,
        };
        rows.copy_to(upload.slice.mapped)?;
        let start = (upload.slice.offset, stored_len);
        let part = Part::Texels(texture.packed_copies(subresource, area, start));
        Ok(Some(Self { to, upload, part }))
    }
}

pub(in crate::driver) fn fill_linear(
    texture: &Texture,
    subresource: u32,
    from: Contents,
) -> Result<(), Error> {
    let Some(mapped) = texture
        .linear
        .as_ref()
        .and_then(|linear| linear.latest().mapped())
    else {
        return Ok(());
    };
    let at = texture.placement(subresource);
    let extent = texture.level_extent(texture.place(subresource).0);
    let (row_len, row_count) = texture.format.rows(extent.width, extent.height);
    let rows = Rows {
        row_len,
        row_count,
        depth: extent.depth,
        from,
        to_row_len: at.row_len.into(),
        to_slice_len: at.slice_len.into(),
    };
    rows.copy_to((mapped + at.offset) as *mut u8)
}

impl Resource {
    fn turns_depth(&self) -> bool {
        self.texture()
            .is_some_and(|texture| texture.format.is_real_for_24_bits())
    }
}

impl Context {
    fn fill_image(
        &mut self,
        commands: vk::CommandBuffer,
        buffer: vk::Buffer,
        (to, image): (&Resource, vk::Image),
        copies: &[vk::BufferImageCopy],
    ) -> Result<(), Error> {
        let device = self.device;
        if !to.turns_depth() {
            unsafe {
                device
                    .raw
                    .cmd_copy_buffer_to_image(commands, buffer, image, GENERAL, copies);
            }
            return Ok(());
        }
        const WORD_LEN: u64 = 4;
        let scratch = self.scratch.take(device, scratch_len(copies), WORD_LEN)?;
        device.copy_depth_in(commands, buffer, image, copies, &scratch);
        self.dirty = Dirty::ALL;
        Ok(())
    }

    fn read_image(
        &mut self,
        commands: vk::CommandBuffer,
        (from, image): (&Resource, vk::Image),
        buffer: vk::Buffer,
        copies: &[vk::BufferImageCopy],
    ) {
        let device = self.device;
        if from.turns_depth() {
            device.copy_depth_out(commands, image, buffer, copies);
            self.dirty = Dirty::ALL;
        } else {
            unsafe {
                device
                    .raw
                    .cmd_copy_image_to_buffer(commands, image, GENERAL, buffer, copies);
            }
        }
    }

    pub(in crate::driver) fn apply(&mut self, staged: &Staged) -> Result<(), Error> {
        let Staged { to, upload, part } = staged;
        upload.use_in(self.submission());
        let commands = self.transfer(&[(*to, true)])?;
        let raw = &self.device.raw;
        let buffer = upload.slice.buffer;
        match part {
            Part::Bytes { start, len } => {
                if let Some(place) = to.buffer() {
                    let copies = [vk::BufferCopy {
                        src_offset: upload.slice.offset,
                        dst_offset: place.offset + start,
                        size: *len,
                    }];
                    unsafe { raw.cmd_copy_buffer(commands, buffer, place.raw, &copies) };
                }
            }
            Part::Texels(copies) => {
                if let Some(image) = to.image() {
                    self.fill_image(commands, buffer, (*to, image), copies)?;
                }
            }
        }
        self.note_upload(staged.upload.slice_len())
    }

    pub(in crate::driver) fn copy(
        &mut self,
        to: &'static Resource,
        from: &'static Resource,
    ) -> Result<(), Error> {
        let count = from
            .texture()
            .map_or(1, |texture| texture.level_count * texture.layer_count);
        for subresource in 0..count {
            self.copy_region(to, subresource, [0; 3], from, subresource, None)?;
        }
        Ok(())
    }

    pub(in crate::driver) fn copy_region(
        &mut self,
        to: &'static Resource,
        to_subresource: u32,
        [x, y, z]: [u32; 3],
        from: &'static Resource,
        from_subresource: u32,
        area: Option<Area>,
    ) -> Result<(), Error> {
        let commands = self.transfer(&[(from, false), (to, true)])?;
        let raw = &self.device.raw;
        let (Contained::Texture(target), Contained::Texture(source)) =
            (&to.contained, &from.contained)
        else {
            let (Some(target), Some(source)) = (to.buffer(), from.buffer()) else {
                return Ok(());
            };
            let (start, end) = area.map_or((0, from.len), |area| {
                (area.left.max(0) as u64, area.right.max(0) as u64)
            });
            let len = end
                .min(from.len)
                .saturating_sub(start)
                .min(to.len.saturating_sub(x.into()));
            if len > 0 {
                let copies = [vk::BufferCopy {
                    src_offset: source.offset + start,
                    dst_offset: target.offset + u64::from(x),
                    size: len,
                }];
                unsafe { raw.cmd_copy_buffer(commands, source.raw, target.raw, &copies) };
            }
            return Ok(());
        };
        let level = source.place(from_subresource).0;
        let area = match area {
            Some(area) => source.stored(area),
            None => Area::whole(source.level_extent(level)),
        };
        if area.is_empty() {
            return Ok(());
        }
        let place = vk::Offset3D {
            x: target.format.stored_width(x) as i32,
            y: y as i32,
            z: z as i32,
        };
        let extent = area.extent();
        match (&source.image, &target.image) {
            (Some(source_image), Some(target_image)) => {
                let from = (source, from_subresource, area.offset());
                let copies = image_copies(from, (target, to_subresource, place), extent);
                unsafe {
                    raw.cmd_copy_image(
                        commands,
                        source_image.raw,
                        GENERAL,
                        target_image.raw,
                        GENERAL,
                        &copies,
                    );
                }
            }
            (Some(image), None) => {
                let layers = source.first_aspect(from_subresource);
                if let Some(linear) = target.linear.as_ref().map(Storage::place) {
                    let corner = area.offset();
                    let part = (linear, target, to_subresource);
                    let copies = linear_copies(part, layers, corner, place, extent);
                    self.read_image(commands, (from, image.raw), linear.raw, &copies);
                }
            }
            (None, Some(image)) => {
                let layers = target.first_aspect(to_subresource);
                if let Some(linear) = source.linear.as_ref().map(Storage::place) {
                    let corner = area.offset();
                    let part = (linear, source, from_subresource);
                    let copies = linear_copies(part, layers, place, corner, extent);
                    self.fill_image(commands, linear.raw, (to, image.raw), &copies)?;
                }
            }
            (None, None) => {
                let (Some(source_memory), Some(target_memory)) = (&source.linear, &target.linear)
                else {
                    return Ok(());
                };
                let (source_memory, target_memory) = (source_memory.place(), target_memory.place());
                let copies = row_copies(
                    (source, from_subresource, area.offset(), source_memory),
                    (target, to_subresource, place, target_memory),
                    extent,
                );
                unsafe {
                    raw.cmd_copy_buffer(commands, source_memory.raw, target_memory.raw, &copies);
                }
            }
        }
        Ok(())
    }

    pub(in crate::driver) fn upload_linear(
        &mut self,
        to: &'static Resource,
        subresource: u32,
        area: Option<Area>,
        linear: &'static Place,
    ) -> Result<(), Error> {
        let Some((image, copies)) = linear_part(to, subresource, area, linear) else {
            return Ok(());
        };
        let commands = self.transfer(&[(to, true)])?;
        self.fill_image(commands, linear.raw, (to, image), &copies)
    }

    pub(in crate::driver) fn download_linear(
        &mut self,
        from: &'static Resource,
        subresource: u32,
        area: Option<Area>,
        linear: &'static Place,
    ) -> Result<(), Error> {
        let Some((image, copies)) = linear_part(from, subresource, area, linear) else {
            return Ok(());
        };
        let commands = self.transfer(&[(from, false)])?;
        self.read_image(commands, (from, image), linear.raw, &copies);
        Ok(())
    }

    pub(in crate::driver) fn blit(
        &mut self,
        (to, to_subresource, to_corners): (&'static Resource, u32, [vk::Offset3D; 2]),
        (from, from_subresource, from_corners): (&'static Resource, u32, [vk::Offset3D; 2]),
        filter: vk::Filter,
    ) -> Result<(), Error> {
        let (Some(target), Some(source)) = (to.texture(), from.texture()) else {
            return Ok(());
        };
        let (Some(target_image), Some(source_image)) = (to.image(), from.image()) else {
            return Ok(());
        };
        let blits = [vk::ImageBlit {
            src_subresource: source.layers(from_subresource),
            src_offsets: from_corners,
            dst_subresource: target.layers(to_subresource),
            dst_offsets: to_corners,
        }];
        let commands = self.transfer(&[(from, false), (to, true)])?;
        let raw = &self.device.raw;
        unsafe {
            raw.cmd_blit_image(
                commands,
                source_image,
                GENERAL,
                target_image,
                GENERAL,
                &blits,
                filter,
            );
        }
        Ok(())
    }

    pub(in crate::driver) fn resolve(
        &mut self,
        to: &'static Resource,
        to_subresource: u32,
        from: &'static Resource,
        from_subresource: u32,
        format: Option<vk::Format>,
    ) -> Result<(), Error> {
        let (Some(target), Some(source)) = (to.texture(), from.texture()) else {
            return Ok(());
        };
        let (Some(target_image), Some(source_image)) = (to.image(), from.image()) else {
            return Ok(());
        };
        let extent = source.level_extent(source.place(from_subresource).0);
        if let Some(format) = format
            && (format != source.format.raw || format != target.format.raw)
            && target.takes_resolved()
        {
            return self.resolve_as(format, (to, to_subresource), (from, from_subresource));
        }
        let commands = self.transfer(&[(from, false), (to, true)])?;
        let regions = [vk::ImageResolve {
            src_subresource: source.layers(from_subresource),
            src_offset: vk::Offset3D::default(),
            dst_subresource: target.layers(to_subresource),
            dst_offset: vk::Offset3D::default(),
            extent,
        }];
        unsafe {
            self.device.raw.cmd_resolve_image(
                commands,
                source_image,
                GENERAL,
                target_image,
                GENERAL,
                &regions,
            );
        }
        Ok(())
    }

    fn resolve_as(
        &mut self,
        format: vk::Format,
        (to, to_subresource): (&'static Resource, u32),
        (from, from_subresource): (&'static Resource, u32),
    ) -> Result<(), Error> {
        let (Some(target), Some(source)) = (to.texture(), from.texture()) else {
            return Ok(());
        };
        let extent = target.level_extent(target.place(to_subresource).0);
        let sampled = vk::ImageUsageFlags::SAMPLED;
        let source_view = part(self.device, from, from_subresource, format, sampled)?;
        self.discard(Garbage::View(source_view));
        let drawn = vk::ImageUsageFlags::COLOR_ATTACHMENT;
        let target_view = part(self.device, to, to_subresource, format, drawn)?;
        self.discard(Garbage::View(target_view));
        let commands = self.use_alone(&[
            Use::reading(from, Phase::Pixels),
            Use::writing(to, Phase::Colors),
        ])?;
        self.dirty = Dirty::ALL;
        self.device.resolve(
            commands,
            &Resolve {
                from: source_view,
                samples: source.samples,
                corner: vk::Offset2D::default(),
                to: target_view,
                area: vk::Extent2D {
                    width: extent.width,
                    height: extent.height,
                }
                .into(),
                written: Written::Color(format),
                way: Way::Average,
            },
        )
    }

    pub(in crate::driver) fn make_levels(
        &mut self,
        resource: &'static Resource,
        range: vk::ImageSubresourceRange,
    ) -> Result<(), Error> {
        let (Some(texture), Some(image)) = (resource.texture(), resource.image()) else {
            return Ok(());
        };
        let last = (range.base_mip_level + range.level_count).min(texture.level_count);
        for level in range.base_mip_level + 1..last {
            let commands = self.transfer(&[(resource, false), (resource, true)])?;
            let part = |level: u32| {
                vk::ImageSubresourceLayers::default()
                    .aspect_mask(texture.format.aspects())
                    .mip_level(level)
                    .base_array_layer(range.base_array_layer)
                    .layer_count(range.layer_count)
            };
            let corners = |level: u32| {
                let extent = texture.level_extent(level);
                let end = vk::Offset3D {
                    x: extent.width as i32,
                    y: extent.height as i32,
                    z: extent.depth as i32,
                };
                [vk::Offset3D::default(), end]
            };
            let blits = [vk::ImageBlit {
                src_subresource: part(level - 1),
                src_offsets: corners(level - 1),
                dst_subresource: part(level),
                dst_offsets: corners(level),
            }];
            unsafe {
                self.device.raw.cmd_blit_image(
                    commands,
                    image,
                    GENERAL,
                    image,
                    GENERAL,
                    &blits,
                    vk::Filter::LINEAR,
                );
            }
        }
        Ok(())
    }

    pub(in crate::driver) fn clear_unordered(
        &mut self,
        view: &'static ShaderView,
        value: ClearValue,
        upload: Option<&Upload>,
    ) -> Result<(), Error> {
        if let Some(upload) = upload {
            upload.use_in(self.submission());
        }
        let commands = self.transfer(&[(view.resource, true)])?;
        let scratch = |_| upload.map(|upload| upload.slice).ok_or(Error::NoGpu);
        match &view.seen {
            Seen::Buffer(range) => {
                let Some(place) = view.resource.buffer() else {
                    return Ok(());
                };
                let part = (place.raw, place.offset + range.offset, range.len);
                let texel = value.texel(range.format);
                texel.fill_buffer(self.device, commands, part, scratch)
            }
            Seen::Image { cleared, .. } => {
                let Some((part, format)) = cleared else {
                    return Ok(());
                };
                let texel = value.texel(*format);
                texel.fill_image(self.device, commands, part, &[], scratch)
            }
        }
    }

    pub(in crate::driver) fn copy_count(
        &mut self,
        to: &'static Resource,
        offset: u64,
        counter: &'static Buffer,
    ) -> Result<(), Error> {
        self.plain_commands()?;
        self.show_everything()?;
        let commands = self.transfer(&[(to, true)])?;
        if let Some(place) = to.buffer() {
            let copies = [vk::BufferCopy {
                src_offset: 0,
                dst_offset: place.offset + offset,
                size: 4,
            }];
            let raw = &self.device.raw;
            unsafe { raw.cmd_copy_buffer(commands, counter.raw, place.raw, &copies) };
        }
        Ok(())
    }
}

impl Texture {
    pub(super) fn first_aspect(&self, subresource: u32) -> vk::ImageSubresourceLayers {
        let both = vk::ImageAspectFlags::DEPTH | vk::ImageAspectFlags::STENCIL;
        let layers = self.layers(subresource);
        if layers.aspect_mask.contains(both) {
            layers.aspect_mask(vk::ImageAspectFlags::DEPTH)
        } else {
            layers
        }
    }
}
