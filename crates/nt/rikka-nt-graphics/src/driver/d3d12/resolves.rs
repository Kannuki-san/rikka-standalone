use rikka_nt_kernel::subsystem::User;
use rikka_vulkan::vk;

use super::heap::{Resource, Texture};
use super::list::{ListSlot, Recording, layers_of, record};
use super::{feedback, view};
use crate::driver::slot::Slot;
use crate::gpu::{EVERYTHING, Error, Format, Numbers, Resolve, Way, Written, volume_of};

const GENERAL: vk::ImageLayout = vk::ImageLayout::GENERAL;

mod mode {
    pub(super) const DECOMPRESS: u32 = 0;
    pub(super) const LEAST: u32 = 1;
    pub(super) const MOST: u32 = 2;
}

#[derive(Clone, Copy)]
struct Step {
    to: &'static Texture,
    to_part: u32,
    place: vk::Offset2D,
    from: &'static Texture,
    from_part: u32,
    corner: vk::Offset2D,
    extent: vk::Extent2D,
    format: Option<vk::Format>,
}

const fn deep(offset: vk::Offset2D) -> vk::Offset3D {
    vk::Offset3D {
        x: offset.x,
        y: offset.y,
        z: 0,
    }
}

impl Step {
    fn new(
        (to, to_part): (Slot<Resource>, u32),
        (from, from_part): (Slot<Resource>, u32),
        format: u32,
    ) -> Option<Self> {
        let from = from.get()?.texture()?;
        let whole = from.level_extent(from.part(from_part).1);
        Some(Self {
            to: to.get()?.texture()?,
            to_part,
            place: vk::Offset2D::default(),
            from,
            from_part,
            corner: vk::Offset2D::default(),
            extent: vk::Extent2D {
                width: whole.width,
                height: whole.height,
            },
            format: Format::color(format).map(|format| format.raw),
        })
    }

    fn seen(&self, texture: &Texture, part: u32) -> vk::Format {
        let is_color = texture.part(part).0 == vk::ImageAspectFlags::COLOR;
        self.format
            .filter(|_| is_color)
            .unwrap_or(texture.format.raw)
    }

    fn is_plain(&self, way: Way) -> bool {
        let color = vk::ImageAspectFlags::COLOR;
        let [from, to] =
            [(self.from, self.from_part), (self.to, self.to_part)].map(|(texture, part)| {
                let is_own = self.seen(texture, part) == texture.format.raw;
                texture.part(part).0 == color && is_own
            });
        way == Way::Average && from && to
    }

    fn copy(&self, recording: &Recording) {
        let copies = [vk::ImageCopy::default()
            .src_subresource(layers_of(self.from, self.from_part))
            .src_offset(deep(self.corner))
            .dst_subresource(layers_of(self.to, self.to_part))
            .dst_offset(deep(self.place))
            .extent(volume_of(self.extent))];
        let raw = &recording.device.raw;
        let (from, to) = (self.from.image, self.to.image);
        unsafe { raw.cmd_copy_image(recording.commands, from, GENERAL, to, GENERAL, &copies) };
    }

    fn resolve_plainly(&self, recording: &Recording) {
        let regions = [vk::ImageResolve::default()
            .src_subresource(layers_of(self.from, self.from_part))
            .src_offset(deep(self.corner))
            .dst_subresource(layers_of(self.to, self.to_part))
            .dst_offset(deep(self.place))
            .extent(volume_of(self.extent))];
        let raw = &recording.device.raw;
        let (from, to) = (self.from.image, self.to.image);
        unsafe { raw.cmd_resolve_image(recording.commands, from, GENERAL, to, GENERAL, &regions) };
    }

    fn resolve(&self, recording: &mut Recording, way: Way) -> Result<(), Error> {
        let is_whole_number = Numbers::of(self.seen(self.from, self.from_part)) != Numbers::Real;
        if self.is_plain(way) || !self.to.is_target || way == Way::Average && is_whole_number {
            if way != Way::Average {
                tracing::warn!("samples resolved to a texture that is no target");
            }
            self.resolve_plainly(recording);
            return Ok(());
        }
        let device = recording.device;
        let seen = self.seen(self.from, self.from_part);
        let from = view::described_part(self.from, self.from_part, seen);
        let seen = self.seen(self.to, self.to_part);
        let (written, usage) = match self.to.part(self.to_part).0 {
            vk::ImageAspectFlags::DEPTH => (
                Written::Depth(seen),
                vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT,
            ),
            vk::ImageAspectFlags::STENCIL => (
                Written::Stencil(seen),
                vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT,
            ),
            _ => (Written::Color(seen), vk::ImageUsageFlags::COLOR_ATTACHMENT),
        };
        let to = view::part(device, self.to, self.to_part, seen, usage)?;
        recording.barrier(EVERYTHING);
        let room = recording.pool.heap_room(device, 1)?;
        device.resolve(
            recording.commands,
            &room,
            &Resolve {
                from,
                samples: self.from.samples,
                corner: self.corner,
                to,
                area: vk::Rect2D {
                    offset: self.place,
                    extent: self.extent,
                },
                written,
                way,
            },
        )?;
        recording.tell_again();
        recording.forget_bindings();
        recording.barrier(EVERYTHING);
        Ok(())
    }
}

pub(super) fn resolve(
    slot: ListSlot,
    to: Slot<Resource>,
    to_part: u32,
    from: Slot<Resource>,
    from_part: u32,
    format: u32,
) {
    if let Some(step) = Step::new((to, to_part), (from, from_part), format) {
        record(slot, move |recording| {
            recording.stop_drawing();
            step.resolve(recording, Way::Average)
        });
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn resolve_region(
    slot: ListSlot,
    to: Slot<Resource>,
    to_part: u32,
    x: u32,
    y: u32,
    from: Slot<Resource>,
    from_part: u32,
    area: User<[i32; 4]>,
    format: u32,
    mode: u32,
) {
    if feedback::is_way(mode)
        && let (Some(to), Some(from)) = (to.get(), from.get())
    {
        return feedback::resolve(slot, (to, to_part), (from, from_part), mode);
    }
    let Some(mut step) = Step::new((to, to_part), (from, from_part), format) else {
        return;
    };
    step.place = vk::Offset2D {
        x: x as i32,
        y: y as i32,
    };
    if let Some(area) = area.given().and_then(|area| area.read().ok()) {
        let area = crate::driver::area_of(area);
        (step.corner, step.extent) = (area.offset, area.extent);
    }
    record(slot, move |recording| {
        recording.stop_drawing();
        let way = match mode {
            mode::DECOMPRESS => {
                step.copy(recording);
                return Ok(());
            }
            mode::LEAST => Way::Least,
            mode::MOST => Way::Most,
            _ => Way::Average,
        };
        step.resolve(recording, way)
    });
}
