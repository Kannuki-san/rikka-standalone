use std::sync::Arc;

use rikka_vulkan::vk;

use crate::core::convert::{ConvertPlane, ConvertPush, DEEP_FORMAT, FX_FORMAT};
use crate::core::device::RenderDevice;
use crate::core::image::{ImageAccess, QueueTransfer, color_subresource_range, image_barrier};
use crate::drm::format::{PlanarLayout, SAMPLE_USE, TextureFormat, TextureLayout};
use crate::drm::image::{DmabufSpec, bind_shared, create_image, create_placed, import_memory};
use crate::drm::ycbcr::Ycbcr;
use crate::error::{Error, Result};
use crate::video::VideoPlane;

const PLANE_ASPECTS: [vk::ImageAspectFlags; 3] = [
    vk::ImageAspectFlags::PLANE_0,
    vk::ImageAspectFlags::PLANE_1,
    vk::ImageAspectFlags::PLANE_2,
];

pub(crate) struct PlanarDmabuf {
    device: Arc<RenderDevice>,
    image: vk::Image,
    memory: Vec<vk::DeviceMemory>,
    layout: PlanarLayout,
    extent: vk::Extent2D,
    ycbcr: Ycbcr,
}

impl PlanarDmabuf {
    pub(crate) fn planes(&self) -> [ConvertPlane; 3] {
        let formats = self.layout.views;
        std::array::from_fn(|index| {
            let index = index.min(formats.len() - 1);
            ConvertPlane {
                plane: VideoPlane {
                    image: self.image,
                    aspect: PLANE_ASPECTS[index],
                    view_format: formats[index],
                },
                linear: true,
            }
        })
    }

    pub(crate) fn extent(&self) -> vk::Extent2D {
        self.extent
    }

    pub(crate) fn convert_push(&self) -> ConvertPush {
        ConvertPush {
            rows: self.ycbcr.rows(self.layout.bit_depth),
            uv_scale: [1.0, 1.0],
            chroma_packed: self.layout.chroma_packed,
            chroma_swapped: self.layout.chroma_swapped,
            chroma_offset: self.ycbcr.chroma_offset(),
        }
    }

    pub(crate) fn converted_format(&self) -> vk::Format {
        match self.layout.bit_depth > 8 {
            true => DEEP_FORMAT,
            false => FX_FORMAT,
        }
    }

    pub(crate) fn acquire(&self) -> vk::ImageMemoryBarrier2<'static> {
        image_barrier(
            self.image,
            ImageAccess::FOREIGN_READY,
            ImageAccess::FRAGMENT_SAMPLED,
            QueueTransfer::acquire(self.device.queue_family()),
            color_subresource_range(),
        )
    }

    pub(crate) fn release(&self) -> vk::ImageMemoryBarrier2<'static> {
        image_barrier(
            self.image,
            ImageAccess::FRAGMENT_SAMPLED,
            ImageAccess::EXTERNAL,
            QueueTransfer::release(self.device.queue_family()),
            color_subresource_range(),
        )
    }
}

impl std::fmt::Debug for PlanarDmabuf {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlanarDmabuf")
            .field("width", &self.extent.width)
            .field("height", &self.extent.height)
            .field("planes", &self.layout.views.len())
            .finish_non_exhaustive()
    }
}

impl Drop for PlanarDmabuf {
    fn drop(&mut self) {
        unsafe {
            self.device.handle().destroy_image(self.image);
            for memory in self.memory.drain(..) {
                self.device.handle().free_memory(memory);
            }
        }
    }
}

pub(crate) fn import_planar(
    device: Arc<RenderDevice>,
    spec: &DmabufSpec<'_>,
    format: TextureFormat,
    ycbcr: Ycbcr,
) -> Result<PlanarDmabuf> {
    let TextureLayout::Planar(layout) = format.layout else {
        return Err(Error::Invalid("DRM format is not planar".to_owned()));
    };
    let spec = &spec.explicit(&device, format.first_plane())?;
    let modifier = spec.check_import(&device, format.image, SAMPLE_USE, layout.views)?;
    if spec.planes.len() != layout.views.len() {
        return Err(Error::Invalid(format!(
            "DRM format {:#010x} has {} planes, not {}",
            spec.fourcc,
            layout.views.len(),
            spec.planes.len()
        )));
    }
    let disjoint = spec.is_disjoint(&modifier);

    let aspects: Vec<_> = PLANE_ASPECTS[..spec.planes.len()]
        .iter()
        .map(|aspect| Some(*aspect))
        .collect();
    let (image, places) = match disjoint {
        true => create_placed(
            &device,
            spec,
            format.image,
            SAMPLE_USE.usage,
            layout.views,
            &aspects,
        )?,
        false => {
            let image = create_image(
                &device,
                spec,
                format.image,
                SAMPLE_USE.usage,
                layout.views,
                false,
            )?;
            (image, Vec::new())
        }
    };
    device.set_object_name(image, "rikka.dmabuf.planar");
    let mut import = PlanarDmabuf {
        device: device.clone(),
        image,
        memory: Vec::new(),
        layout,
        extent: spec.extent(),
        ycbcr,
    };

    if disjoint {
        for (plane, place) in spec.planes.iter().zip(&places) {
            let memory = import_memory(&device, plane.fd, place.needs, None)?;
            import.memory.push(memory);
        }

        let mut plane_infos: Vec<vk::BindImagePlaneMemoryInfo> = (0..spec.planes.len())
            .map(|index| vk::BindImagePlaneMemoryInfo::default().plane_aspect(PLANE_ASPECTS[index]))
            .collect();
        let binds: Vec<vk::BindImageMemoryInfo<'_>> = plane_infos
            .iter_mut()
            .zip(import.memory.iter().zip(&places))
            .map(|(plane, (memory, place))| {
                vk::BindImageMemoryInfo::default()
                    .image(image)
                    .memory(*memory)
                    .memory_offset(place.offset)
                    .push_next(plane)
            })
            .collect();
        unsafe { device.handle().bind_image_memory2(&binds)? };
    } else {
        import
            .memory
            .push(bind_shared(&device, image, spec.planes)?);
    }

    Ok(import)
}
