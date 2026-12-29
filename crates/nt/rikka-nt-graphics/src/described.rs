use rikka_vulkan::vk;

use crate::allocation::Texture;
use crate::driver::Description;
use crate::gpu::Format;
use crate::shared::{Backing, Order, SharedMemory};

/// What is known of an image that others open as a texture.
#[derive(Clone, Copy, Debug)]
pub struct ImageDescription {
    pub format: vk::Format,
    pub width: u32,
    pub height: u32,
    pub level_count: u32,
    pub layer_count: u32,
    pub usage: vk::ImageUsageFlags,
}

const SHADER_RESOURCE: u32 = 0x8;
const RENDER_TARGET: u32 = 0x20;
const DEPTH: u32 = 0x40;
const UNORDERED: u32 = 0x80;
const IS_SHARED: u32 = 0x2;
const WITH_HANDLES: u32 = 0x800;

const WITHOUT_TYPE: [u32; 27] = [
    1, 5, 9, 15, 19, 21, 22, 23, 27, 33, 39, 44, 46, 47, 48, 53, 60, 70, 73, 76, 79, 82, 90, 92,
    94, 97, 100,
];

impl ImageDescription {
    /// What an image is like, if it is one Direct3D can have as well.
    #[must_use]
    pub fn new(asked: &vk::ImageCreateInfo<'_>) -> Option<Self> {
        let is_plain = asked.image_type == vk::ImageType::TYPE_2D
            && asked.samples == vk::SampleCountFlags::TYPE_1
            && asked.tiling == vk::ImageTiling::OPTIMAL;
        let description = Self {
            format: asked.format,
            width: asked.extent.width,
            height: asked.extent.height,
            level_count: asked.mip_levels,
            layer_count: asked.array_layers,
            usage: asked.usage,
        };
        (is_plain && description.number().is_some()).then_some(description)
    }

    fn number(&self) -> Option<u32> {
        const NUMBERS: std::ops::RangeInclusive<u32> = 1..=132;
        let is_depth = self
            .usage
            .contains(vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT);
        NUMBERS
            .filter(|number| !WITHOUT_TYPE.contains(number))
            .find(|number| {
                let format = if is_depth {
                    Format::depth(*number)
                } else {
                    Format::color(*number)
                };
                format.is_some_and(|format| format.raw == self.format)
            })
    }

    fn binds(&self) -> u32 {
        const BINDS: [(vk::ImageUsageFlags, u32); 4] = [
            (vk::ImageUsageFlags::SAMPLED, SHADER_RESOURCE),
            (vk::ImageUsageFlags::COLOR_ATTACHMENT, RENDER_TARGET),
            (vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT, DEPTH),
            (vk::ImageUsageFlags::STORAGE, UNORDERED),
        ];
        BINDS
            .into_iter()
            .filter(|(usage, _)| self.usage.contains(*usage))
            .fold(0, |all, (_, bind)| all | bind)
    }

    fn of_runtime(&self, number: u32, has_handles: bool) -> Vec<u8> {
        const LEN: u32 = 104;
        const VERSION: u32 = 4;
        const TEXTURE_2D: u32 = 3;
        let misc = if has_handles {
            IS_SHARED | WITH_HANDLES
        } else {
            IS_SHARED
        };
        let surface = [self.width, self.height, number, 1, 0];
        let turns = [0, 0, 0];
        let texture = [
            self.width,
            self.height,
            self.level_count,
            self.layer_count,
            number,
            1,
            0,
            0,
            self.binds(),
            0,
            misc,
        ];
        let words = [LEN, VERSION]
            .into_iter()
            .chain(surface)
            .chain(turns)
            .chain([has_handles.into(), 0, 0, 0, TEXTURE_2D])
            .chain(texture);
        words.flat_map(u32::to_le_bytes).collect()
    }

    fn of_driver(&self, number: u32) -> Vec<u8> {
        const UNORDERED_OF_DRIVER: u32 = 0x100;
        const TEXTURE_2D: u32 = 3;
        let binds = self.binds();
        let bind = if binds & UNORDERED == 0 {
            binds
        } else {
            binds & !UNORDERED | UNORDERED_OF_DRIVER
        };
        let description = Description {
            dimension: TEXTURE_2D,
            bind,
            misc: IS_SHARED,
            format: number,
            samples: 1,
            level_count: self.level_count,
            layer_count: self.layer_count,
            width: self.width,
            height: self.height,
            depth: 1,
            ..Description::default()
        };
        description.bytes()
    }
}

impl SharedMemory {
    /// The memory of an image, for Direct3D to open it as a texture: by
    /// handles, or by a number.
    #[must_use]
    pub fn of_image(
        backing: Backing,
        order: Order,
        image: &ImageDescription,
        has_handles: bool,
    ) -> Self {
        let number = image.number().unwrap_or_default();
        let memory = Self::described(Texture {
            runtime: image.of_runtime(number, has_handles),
            driver: image.of_driver(number),
        });
        memory.provide(backing, Some(order));
        memory
    }
}
