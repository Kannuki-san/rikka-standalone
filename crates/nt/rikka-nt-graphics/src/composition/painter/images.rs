use ash::vk;

use crate::gpu::{Device, Error, Image, Timeline};
use crate::swapchain::{COLOR, IMAGE_FORMAT};

#[derive(Debug)]
pub(super) struct Sheet {
    pub(super) image: Image,
    pub(super) view: vk::ImageView,
    pub(super) extent: [u32; 2],
    free_after: u64,
    age: u32,
}

impl Sheet {
    fn new(device: &Device, extent: [u32; 2]) -> Result<Self, Error> {
        let [width, height] = extent;
        let information = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(IMAGE_FORMAT)
            .extent(vk::Extent3D {
                width,
                height,
                depth: 1,
            })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(
                vk::ImageUsageFlags::SAMPLED
                    | vk::ImageUsageFlags::COLOR_ATTACHMENT
                    | vk::ImageUsageFlags::TRANSFER_SRC
                    | vk::ImageUsageFlags::TRANSFER_DST,
            );
        let image = Image::new(device, &information)?;
        let information = vk::ImageViewCreateInfo::default()
            .image(image.raw)
            .view_type(vk::ImageViewType::TYPE_2D)
            .format(IMAGE_FORMAT)
            .subresource_range(COLOR);
        let view = unsafe { device.raw.create_image_view(&information, None)? };
        Ok(Self {
            image,
            view,
            extent,
            free_after: 0,
            age: 0,
        })
    }

    fn destroy(self, device: &Device) {
        unsafe { device.raw.destroy_image_view(self.view, None) };
        self.image.destroy(device);
    }
}

#[derive(Debug, Default)]
pub(super) struct Sheets(Vec<Sheet>);

impl Sheets {
    pub(super) fn take(
        &mut self,
        device: &Device,
        timeline: &Timeline,
        extent: [u32; 2],
    ) -> Result<Sheet, Error> {
        const STEP: u32 = 64;
        let wanted = extent.map(|len| len.max(1).next_multiple_of(STEP));
        let fitting = self
            .0
            .iter()
            .position(|sheet| sheet.extent == wanted && timeline.is_finished(sheet.free_after));
        match fitting {
            Some(index) => {
                let mut sheet = self.0.swap_remove(index);
                sheet.age = 0;
                Ok(sheet)
            }
            None => Sheet::new(device, wanted),
        }
    }

    pub(super) fn give_back(
        &mut self,
        device: &Device,
        timeline: &Timeline,
        sheets: Vec<Sheet>,
        after: u64,
    ) {
        const MOST_AGE: u32 = 120;
        for sheet in &mut self.0 {
            sheet.age += 1;
        }
        let is_old =
            |sheet: &mut Sheet| sheet.age > MOST_AGE && timeline.is_finished(sheet.free_after);
        for old in self.0.extract_if(.., is_old).collect::<Vec<_>>() {
            old.destroy(device);
        }
        self.0.extend(sheets.into_iter().map(|sheet| Sheet {
            free_after: after,
            ..sheet
        }));
    }
}
