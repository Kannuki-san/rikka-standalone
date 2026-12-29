use rikka_vulkan::vk;

use super::context::{Context, Garbage};
use super::copy::Area;
use super::resource::{Memory, Resource, Texture};
use crate::gpu::Error;

#[derive(Clone, Copy, Debug)]
pub(in crate::driver) struct Stretch {
    pub(in crate::driver) filter: vk::Filter,
    pub(in crate::driver) mirrors: [bool; 2],
}

#[derive(Clone, Copy, Debug)]
pub(in crate::driver) struct Side {
    pub(in crate::driver) resource: &'static Resource,
    pub(in crate::driver) part: u32,
    pub(in crate::driver) area: Area,
}

impl Side {
    fn is_whole(&self) -> bool {
        self.resource.texture().is_some_and(|texture| {
            let level = texture.place(self.part).0;
            let whole = Area::whole(texture.level_extent(level));
            self.area.extent() == whole.extent() && self.area.offset() == vk::Offset3D::default()
        })
    }

    fn has_samples(&self) -> bool {
        let texture = self.resource.texture();
        texture.is_some_and(|texture| texture.samples != vk::SampleCountFlags::TYPE_1)
    }
}

fn corners(area: &Area, mirrors: [bool; 2]) -> [vk::Offset3D; 2] {
    let (mut from, extent) = (area.offset(), area.extent());
    let mut to = vk::Offset3D {
        x: from.x + extent.width as i32,
        y: from.y + extent.height as i32,
        z: from.z + extent.depth as i32,
    };
    if mirrors[0] {
        std::mem::swap(&mut from.x, &mut to.x);
    }
    if mirrors[1] {
        std::mem::swap(&mut from.y, &mut to.y);
    }
    [from, to]
}

impl Context {
    fn without_samples(&mut self, source: &Side) -> Result<Option<&'static Resource>, Error> {
        let Some(texture) = source.resource.texture() else {
            return Ok(None);
        };
        let plain = Texture {
            image: None,
            linear: None,
            is_packed: false,
            samples: vk::SampleCountFlags::TYPE_1,
            ..*texture
        };
        let plain = plain.with_memory(self.device, 0, Memory::Image)?;
        let made: &'static Resource = Box::leak(Box::new(Resource::of_texture(plain, 0)));
        self.welcome(made, false);
        self.resolve(made, source.part, source.resource, source.part, None)?;
        Ok(Some(made))
    }

    pub(in crate::driver) fn stretch(
        &mut self,
        to: Side,
        from: Side,
        how: Stretch,
    ) -> Result<(), Error> {
        let mut resolved = None;
        if from.has_samples() && !to.has_samples() {
            let format = |side: &Side| side.resource.texture().map(|texture| texture.format);
            let is_simple = format(&to) == format(&from)
                && to.is_whole()
                && from.is_whole()
                && to.area.extent() == from.area.extent()
                && how.mirrors == [false; 2];
            if is_simple {
                return self.resolve(to.resource, to.part, from.resource, from.part, None);
            }
            resolved = self.without_samples(&from)?;
        }
        let source = resolved.unwrap_or(from.resource);
        let done = self.blit(
            (to.resource, to.part, corners(&to.area, how.mirrors)),
            (source, from.part, corners(&from.area, [false; 2])),
            how.filter,
        );
        if let Some(resolved) = resolved {
            let resolved = unsafe { Box::from_raw(std::ptr::from_ref(resolved).cast_mut()) };
            self.discard(Garbage::Resource(resolved));
        }
        done
    }
}
