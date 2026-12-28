use ash::vk;
use rikka_nt_video::{Conversion, Light, Placement, Space, Tuning, Turn};

use super::device::DeviceState;
use super::surface::Surface;
use crate::driver::area_of;
use crate::driver::immediate::bound::Dirty;
use crate::driver::immediate::hazards::{Phase, Use};
use crate::driver::immediate::resource::Resource;
use crate::gpu::Error;
use crate::video::{Background, Blend, Format, Layer, Processor, Side, intersection};

#[derive(Clone, Copy, Debug)]
pub(super) struct Place {
    pub(super) surface: &'static Surface,
    pub(super) part: u32,
    pub(super) space: Space,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Shown {
    pub(super) from: Place,
    pub(super) source: [i32; 4],
    pub(super) target: [i32; 4],
    pub(super) mirrors: [bool; 2],
    pub(super) opacity: f32,
    pub(super) is_over: bool,
    pub(super) field: Option<u32>,
    pub(super) tuning: Tuning,
}

impl Surface {
    pub(super) fn is_yuv(&self) -> bool {
        self.format
            .is_some_and(super::formats::LegacyFormat::is_yuv)
    }

    pub(super) fn usual_space(&self) -> Space {
        const LAST_USUAL_HEIGHT: u32 = 576;
        const IS_BT709: u32 = 1 << 2;
        let is_large = self.extent.height > LAST_USUAL_HEIGHT;
        Space::from_flags(if is_large { IS_BT709 } else { 0 }, self.is_yuv())
    }
}

fn unknown() -> Error {
    Error::Call(vk::Result::ERROR_FORMAT_NOT_SUPPORTED)
}

impl DeviceState {
    pub(super) fn side(
        &self,
        place: &Place,
        is_target: bool,
    ) -> Result<(&'static Side, &'static Resource), Error> {
        let surface = place.surface;
        let resource = surface.resource.ok_or_else(unknown)?;
        let make = || {
            let (texture, format) = (surface.texture()?, surface.format?);
            let format = Format::from_letters(format.number)?;
            let subresource = surface.subresource(place.part);
            let (level, layer) = texture.place(subresource);
            let usage = if is_target {
                vk::ImageUsageFlags::COLOR_ATTACHMENT
            } else {
                vk::ImageUsageFlags::SAMPLED
            };
            let size = texture.size(level);
            let image = resource.image()?;
            Side::new(self.device, image, format, size, (level, layer), usage)
                .inspect_err(|error| tracing::error!("failed to view picture: {error}"))
                .ok()
        };
        let side = surface.picture((place.part, is_target), make);
        Ok((side.ok_or_else(unknown)?, resource))
    }

    pub(super) fn show(
        &self,
        to: Place,
        area: [i32; 4],
        fill: Option<[f32; 4]>,
        shown: &[Shown],
    ) -> Result<(), Error> {
        let (side, target) = self.side(&to, true)?;
        let mut uses = vec![Use::writing(target, Phase::Colors)];
        let mut layers = Vec::new();
        for one in shown {
            let (from, resource) = self.side(&one.from, false)?;
            uses.push(Use::reading(resource, Phase::Pixels));
            let conversion = Conversion::new(
                (one.from.space, from.format.depth),
                (to.space, side.format.depth),
                &one.tuning,
                Light::default(),
            );
            let has_alpha = one.is_over && from.format.has_alpha;
            layers.push(Layer {
                from,
                conversion,
                placement: Placement {
                    size: from.size.map(|side| side as f32),
                    source: one.source.map(|edge| edge as f32),
                    target: one.target.map(|edge| edge as f32),
                    turn: Turn::None,
                    mirrors: one.mirrors,
                },
                clip: intersection(area_of(one.target), area_of(area)),
                blend: if has_alpha || one.opacity < 1.0 {
                    Blend::Over
                } else {
                    Blend::ReplaceAll
                },
                opacity: one.opacity,
                has_alpha,
                key: None,
                field: one.field,
                is_top_left: [false; 2],
            });
        }
        to.surface.change();
        let background = fill.map(|color| Background {
            color,
            area: area_of(area),
        });
        self.post(move |pipeline| {
            let context = &mut pipeline.context;
            let commands = context.use_alone(&uses)?;
            let device = context.device;
            Processor::of(device)?.record(device, commands, side, background, &layers)?;
            context.dirty = Dirty::ALL;
            Ok(())
        });
        Ok(())
    }
}
