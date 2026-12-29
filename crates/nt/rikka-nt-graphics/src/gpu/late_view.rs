use std::sync::OnceLock;

use rikka_vulkan::vk;

use super::{Device, Error};

#[derive(Debug)]
pub(crate) struct LateView {
    described: vk::ImageViewCreateInfo<'static>,
    usage: vk::ImageUsageFlags,
    made: OnceLock<vk::ImageView>,
}

impl LateView {
    pub(crate) fn new(
        described: vk::ImageViewCreateInfo<'static>,
        usage: vk::ImageUsageFlags,
    ) -> Self {
        Self {
            described,
            usage,
            made: OnceLock::new(),
        }
    }

    pub(crate) fn of(view: vk::ImageView) -> Self {
        Self {
            made: OnceLock::from(view),
            ..Self::new(
                vk::ImageViewCreateInfo::default(),
                vk::ImageUsageFlags::empty(),
            )
        }
    }

    pub(crate) fn described(&self) -> vk::ImageViewCreateInfo<'static> {
        self.described
    }

    pub(crate) fn get(&self, device: &Device) -> Result<vk::ImageView, Error> {
        if let Some(made) = self.made.get() {
            return Ok(*made);
        }
        let mut only = vk::ImageViewUsageCreateInfo::default().usage(self.usage);
        let information = self.described.push_next(&mut only);
        let view = unsafe { device.raw.create_image_view(&information)? };
        let kept = *self.made.get_or_init(|| view);
        if kept != view {
            unsafe { device.raw.destroy_image_view(view) };
        }
        Ok(kept)
    }

    pub(crate) fn destroy(&self, device: &Device) {
        if let Some(made) = self.made.get() {
            unsafe { device.raw.destroy_image_view(*made) };
        }
    }
}
