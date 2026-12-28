use std::fs::File;
use std::io;
use std::path::Path;

use gbm::{BufferObjectFlags, Device, Format, Modifier};
use rikka_sync::Mutex;

use crate::feedback::Formats;
use crate::plain::plain_memory;
use crate::{Dmabuf, Error, Plane, Result};

const LINEAR: u64 = 0;
const UNCACHED_BACKEND: &str = "nvidia";
const BYTES: u32 = u32::from_le_bytes(*b"R8  ");

/// What a buffer is used for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    /// The processor reads or writes it.
    pub is_mapped: bool,
}

/// Makes buffers that both apps and the compositor can use.
pub struct Allocator {
    device: Mutex<Device<File>>,
    formats: Formats,
    is_uncached_by_devices: bool,
}

/// How an image with half as many colors as pixels each way is laid out.
#[derive(Clone, Copy)]
struct Planar {
    sample_len: u32,
    /// Whether both colors lie side by side in one plane.
    has_pairs: bool,
}

impl Planar {
    fn of(fourcc: u32) -> Option<Self> {
        let (sample_len, has_pairs) = match &fourcc.to_le_bytes() {
            b"NV12" => (1, true),
            b"P010" => (2, true),
            b"YV12" => (1, false),
            _ => return None,
        };
        Some(Self {
            sample_len,
            has_pairs,
        })
    }
}

impl std::fmt::Debug for Allocator {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Allocator").finish_non_exhaustive()
    }
}

fn pixel_len(fourcc: u32) -> u32 {
    match &fourcc.to_le_bytes() {
        b"R8  " => 1,
        b"RG16" => 2,
        b"AB4H" => 8,
        _ => 4,
    }
}

impl Allocator {
    pub(crate) fn open(node: &Path, formats: Formats) -> Result<Self> {
        let device = Device::new(File::options().read(true).write(true).open(node)?)?;
        Ok(Self {
            is_uncached_by_devices: device.backend_name().starts_with(UNCACHED_BACKEND),
            device: Mutex::new(device),
            formats,
        })
    }

    /// Makes an image that nothing has been drawn into.
    pub fn allocate(&self, width: u32, height: u32, fourcc: u32, usage: Usage) -> Result<Dmabuf> {
        match Planar::of(fourcc) {
            Some(planar) => self.allocate_planar(width, height, fourcc, planar),
            None => self.allocate_whole(width, height, fourcc, usage),
        }
    }

    /// Makes room for bytes that are no image.
    pub fn allocate_bytes(&self, len: u32) -> Result<Dmabuf> {
        self.allocate_plain(len, 1, BYTES)
    }

    /// Makes an image in memory of the processor, one row behind the other.
    fn allocate_plain(&self, width: u32, height: u32, fourcc: u32) -> Result<Dmabuf> {
        const ROW_ALIGNMENT: u32 = 256;
        let stride = (width * pixel_len(fourcc)).next_multiple_of(ROW_ALIGNMENT);
        Ok(Dmabuf {
            width,
            height,
            fourcc,
            modifier: LINEAR,
            file: plain_memory(u64::from(stride) * u64::from(height))?,
            planes: vec![Plane { offset: 0, stride }],
            is_uncached_by_devices: self.is_uncached_by_devices,
        })
    }

    /// Makes an image whose colors lie in planes of their own, one behind the
    /// other in the rows of a larger image.
    fn allocate_planar(
        &self,
        width: u32,
        height: u32,
        fourcc: u32,
        planar: Planar,
    ) -> Result<Dmabuf> {
        let usage = Usage { is_mapped: true };
        let (width_of_rows, rows) = (
            width.next_multiple_of(2) * planar.sample_len,
            height.next_multiple_of(2),
        );
        let whole = self.allocate_whole(width_of_rows, rows + rows / 2, BYTES, usage)?;
        let Some(first) = whole.planes.first() else {
            return Err(Error::Format(fourcc));
        };
        let (start, stride) = (first.offset, first.stride);
        let behind = start + stride * rows;
        let mut planes = vec![Plane {
            offset: start,
            stride,
        }];
        match planar.has_pairs {
            true => planes.push(Plane {
                offset: behind,
                stride,
            }),
            false => planes.extend([0, rows / 2].map(|rows| Plane {
                offset: behind + stride / 2 * rows,
                stride: stride / 2,
            })),
        }
        Ok(Dmabuf {
            width,
            height,
            fourcc,
            planes,
            ..whole
        })
    }

    fn allocate_whole(&self, width: u32, height: u32, fourcc: u32, usage: Usage) -> Result<Dmabuf> {
        let format = Format::try_from(fourcc).map_err(|_| Error::Format(fourcc))?;
        let known = self.formats.modifiers.get(&fourcc);
        let modifiers: Vec<_> = match usage.is_mapped {
            true => vec![Modifier::from(LINEAR)],
            false => known
                .into_iter()
                .flatten()
                .map(|modifier| Modifier::from(*modifier))
                .collect(),
        };
        let device = self.device.lock();
        let object = device.create_buffer_object_with_modifiers2::<()>(
            width,
            height,
            format,
            modifiers.into_iter(),
            BufferObjectFlags::RENDERING,
        );
        let object = match object {
            Ok(object) => object,
            Err(error) if usage.is_mapped => {
                tracing::debug!(%error, "graphics device makes no image the processor can use");
                return self.allocate_plain(width, height, fourcc);
            }
            Err(_) => device.create_buffer_object::<()>(
                width,
                height,
                format,
                BufferObjectFlags::RENDERING,
            )?,
        };
        let count = object.plane_count() as i32;
        let plane = |index| Plane {
            offset: object.offset(index),
            stride: object.stride_for_plane(index),
        };
        Ok(Dmabuf {
            width,
            height,
            fourcc,
            modifier: object.modifier().into(),
            file: object.fd().map_err(io::Error::other)?,
            planes: (0..count).map(plane).collect(),
            is_uncached_by_devices: false,
        })
    }
}
