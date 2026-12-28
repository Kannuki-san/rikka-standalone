use std::fs::File;
use std::io;
use std::path::Path;

use gbm::{BufferObjectFlags, Device, Format, Modifier};
use rikka_sync::Mutex;

use crate::feedback::Formats;
use crate::{Dmabuf, Error, Plane, Result};

const LINEAR: u64 = 0;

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
}

impl std::fmt::Debug for Allocator {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Allocator").finish_non_exhaustive()
    }
}

impl Allocator {
    pub(crate) fn open(node: &Path, formats: Formats) -> Result<Self> {
        let file = File::options().read(true).write(true).open(node)?;
        Ok(Self {
            device: Mutex::new(Device::new(file)?),
            formats,
        })
    }

    /// Makes an image that nothing has been drawn into.
    pub fn allocate(&self, width: u32, height: u32, fourcc: u32, usage: Usage) -> Result<Dmabuf> {
        let format = Format::try_from(fourcc).map_err(|_| Error::Format(fourcc))?;
        let known = self.formats.modifiers.get(&fourcc);
        let modifiers: Vec<_> = match usage.is_mapped {
            true => vec![Modifier::from(LINEAR)],
            false => known.into_iter().flatten().map(|modifier| Modifier::from(*modifier)).collect(),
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
            Err(error) if usage.is_mapped => return Err(error.into()),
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
        })
    }
}
