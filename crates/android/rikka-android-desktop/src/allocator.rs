use std::fs::File;
use std::io;
use std::path::Path;

use gbm::{BufferObject, BufferObjectFlags, Device, Format, Modifier};
use rikka_sync::Mutex;

use crate::feedback::Formats;
use crate::plain::plain_memory;
use crate::{Dmabuf, Error, Plane, Result};

const LINEAR: u64 = 0;
const UNCACHED_BACKEND: &str = "nvidia";
const SPARE_LEN: u64 = 1 << 16;
const ROW_ALIGNMENT: u32 = 256;
const PLANE_ALIGNMENT: u32 = 4096;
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

#[derive(Clone, Copy)]
struct Planar {
    sample_len: u32,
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

    /// The shortest rows with which all planes begin where drivers of NVIDIA
    /// look for them.
    fn stride(self, width_of_rows: u32, rows: u32) -> u32 {
        let shortest = width_of_rows.next_multiple_of(ROW_ALIGNMENT);
        let mut strides = (shortest..).step_by(ROW_ALIGNMENT as usize);
        let is_aligned = |stride: &u32| {
            let plane = match self.has_pairs {
                true => stride * rows,
                false => stride / 2 * (rows / 2),
            };
            plane.is_multiple_of(PLANE_ALIGNMENT)
        };
        strides.find(is_aligned).unwrap_or(shortest)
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

    fn allocate_plain(&self, width: u32, height: u32, fourcc: u32) -> Result<Dmabuf> {
        let stride = (width * pixel_len(fourcc)).next_multiple_of(ROW_ALIGNMENT);
        self.allocate_rows(width, height, fourcc, stride)
    }

    fn allocate_rows(&self, width: u32, height: u32, fourcc: u32, stride: u32) -> Result<Dmabuf> {
        let len = u64::from(stride) * u64::from(height);
        Ok(Dmabuf {
            width,
            height,
            fourcc,
            modifier: LINEAR,
            file: plain_memory(len + SPARE_LEN, self.is_uncached_by_devices)?,
            planes: vec![Plane { offset: 0, stride }],
            is_uncached_by_devices: self.is_uncached_by_devices,
        })
    }

    fn allocate_planar(
        &self,
        width: u32,
        height: u32,
        fourcc: u32,
        planar: Planar,
    ) -> Result<Dmabuf> {
        let (width_of_rows, rows) = (
            width.next_multiple_of(2) * planar.sample_len,
            height.next_multiple_of(2),
        );
        let all_rows = rows + rows / 2;
        let made = self.allocate_linear(width_of_rows, all_rows, BYTES);
        let whole = made.or_else(|_| {
            let stride = planar.stride(width_of_rows, rows);
            self.allocate_rows(width_of_rows, all_rows, BYTES, stride)
        })?;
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
        if usage.is_mapped {
            let made = self.allocate_linear(width, height, fourcc);
            return made.or_else(|_| self.allocate_plain(width, height, fourcc));
        }
        let format = Format::try_from(fourcc).map_err(|_| Error::Format(fourcc))?;
        let known = self.formats.modifiers.get(&fourcc);
        let modifiers = known.into_iter().flatten();
        let modifiers = modifiers.map(|modifier| Modifier::from(*modifier));
        let device = self.device.lock();
        let object = device
            .create_buffer_object_with_modifiers2::<()>(
                width,
                height,
                format,
                modifiers,
                BufferObjectFlags::RENDERING,
            )
            .or_else(|_| {
                device.create_buffer_object(width, height, format, BufferObjectFlags::RENDERING)
            })?;
        described(&object, fourcc)
    }

    /// Makes an image that the processor can use too, if the graphics device
    /// makes such.
    fn allocate_linear(&self, width: u32, height: u32, fourcc: u32) -> Result<Dmabuf> {
        let format = Format::try_from(fourcc).map_err(|_| Error::Format(fourcc))?;
        let device = self.device.lock();
        let object = device.create_buffer_object_with_modifiers2::<()>(
            width,
            height,
            format,
            [Modifier::from(LINEAR)].into_iter(),
            BufferObjectFlags::RENDERING,
        );
        let object = object.inspect_err(|error| {
            tracing::debug!(%error, "graphics device makes no image the processor can use");
        })?;
        described(&object, fourcc)
    }
}

fn described(object: &BufferObject<()>, fourcc: u32) -> Result<Dmabuf> {
    let count = object.plane_count() as i32;
    let plane = |index| Plane {
        offset: object.offset(index),
        stride: object.stride_for_plane(index),
    };
    Ok(Dmabuf {
        width: object.width(),
        height: object.height(),
        fourcc,
        modifier: object.modifier().into(),
        file: object.fd().map_err(io::Error::other)?,
        planes: (0..count).map(plane).collect(),
        is_uncached_by_devices: false,
    })
}
