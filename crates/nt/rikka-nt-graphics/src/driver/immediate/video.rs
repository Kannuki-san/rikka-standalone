use super::context::Context;
use super::resource::{Resource, Texture};
use crate::gpu::{Error, Layout};
use crate::video::Decoded;

impl Texture {
    pub(in crate::driver) fn size(&self, level: u32) -> [u32; 2] {
        let extent = self.level_extent(level);
        let texels = match self.format.layout {
            Layout::Pairs => 2,
            Layout::Whole | Layout::Planes | Layout::ThreePlanes { .. } => 1,
        };
        [extent.width * texels, extent.height]
    }
}

impl Context {
    pub(in crate::driver) fn take_decoded(
        &mut self,
        to: &'static Resource,
        (level, layer): (u32, u32),
        decoded: &Decoded,
    ) -> Result<(), Error> {
        let (Some(texture), Some(image)) = (to.texture(), to.image()) else {
            return Ok(());
        };
        let commands = self.transfer(&[(to, true)])?;
        let size = texture.size(level);
        decoded.copy_to(&self.device.raw, commands, image, (level, layer), size);
        self.wait_until(decoded.ready);
        let count = self.submit(&[], &[])?;
        decoded.release.after(&self.timeline, count);
        Ok(())
    }
}
