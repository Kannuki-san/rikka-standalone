use rikka_vulkan::vk;

use crate::core::image::Texels;

#[derive(Default)]
pub(super) struct Writes {
    pub(super) fresh: bool,
    pub(super) clears: bool,
    pub(super) placed: Vec<(Texels, usize)>,
    pub(super) copies: Vec<(usize, CopySource)>,
    pub(super) texels: Option<Texels>,
}

pub(super) enum CopySource {
    Staged(vk::DeviceMemoryImageCopyKHR<'static>),
    Image(vk::Image, vk::ImageCopy2<'static>),
}
