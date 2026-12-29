use std::io;
use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use rikka_android_binder::{Caller, Error, ParcelFile, Result};
use rikka_android_codecs::Images;
use rikka_android_desktop::{Allocator, Dmabuf, Usage};
use rikka_android_gralloc::{BufferUsage, Description, HARDWARE, NOTES_LEN, PixelFormat};
use rikka_android_interfaces::android::hardware::common::NativeHandle;
use rikka_android_interfaces::android::hardware::graphics::allocator::{
    AllocationResult, BufferDescriptorInfo, IAllocator,
};
use rikka_android_types::{HardwareBuffer, ImageShape};
use rustix::fs::MemfdFlags;

const NOTES: &str = "rikka-buffer-notes";
const BAD_DESCRIPTOR: i32 = 1;
const NO_RESOURCES: i32 = 2;
const UNSUPPORTED: i32 = 3;

static NEXT: AtomicU64 = AtomicU64::new(1);

pub(crate) struct BufferAllocator(pub(crate) Arc<Allocator>);

#[derive(Debug)]
struct Wish {
    width: u32,
    height: u32,
    layers: u32,
    format: PixelFormat,
    usage: BufferUsage,
}

impl Wish {
    fn new(descriptor: Option<BufferDescriptorInfo>) -> Result<Self> {
        let descriptor =
            descriptor.ok_or_else(|| Error::service_specific(BAD_DESCRIPTOR, "no descriptor"))?;
        let side = |len: i32| len.max(1) as u32;
        Ok(Self {
            width: side(descriptor.width),
            height: side(descriptor.height),
            layers: side(descriptor.layer_count),
            format: PixelFormat(descriptor.format.0),
            usage: BufferUsage(descriptor.usage.0 as u64),
        })
    }

    fn is_supported(&self) -> bool {
        self.layers == 1 && self.format.fourcc().is_some()
    }
}

impl BufferAllocator {
    fn allocate(&self, wish: &Wish) -> Result<(Description, [OwnedFd; 2])> {
        let fourcc = wish
            .format
            .fourcc()
            .filter(|_| wish.is_supported())
            .ok_or_else(|| Error::service_specific(UNSUPPORTED, "unsupported buffer"))?;
        let usage = Usage {
            is_mapped: wish.usage.is_mapped(),
        };
        tracing::debug!(?wish, "allocates");
        let made = match wish.format {
            PixelFormat::BLOB => self.0.allocate_bytes(wish.width),
            _ => self.0.allocate(wish.width, wish.height, fourcc, usage),
        };
        let buffer = made.map_err(|error| {
            tracing::warn!(?error, ?wish, "failed to allocate a buffer");
            Error::service_specific(NO_RESOURCES, error.to_string())
        })?;
        let notes =
            rustix::fs::memfd_create(NOTES, MemfdFlags::CLOEXEC).map_err(std::io::Error::from)?;
        rustix::fs::ftruncate(&notes, NOTES_LEN as u64).map_err(std::io::Error::from)?;
        let len = rustix::fs::seek(&buffer.file, rustix::fs::SeekFrom::End(0)).unwrap_or(0);
        let mut description = Description {
            width: wish.width,
            height: wish.height,
            layers: wish.layers,
            format: wish.format.0,
            fourcc,
            usage: wish.usage.0,
            modifier: buffer.modifier,
            identity: u64::from(std::process::id()) << 32 | NEXT.fetch_add(1, Ordering::Relaxed),
            len,
            plane_count: buffer.planes.len() as u32,
            is_uncached_by_devices: buffer.is_uncached_by_devices
                && wish.format != PixelFormat::BLOB,
            ..Description::default()
        };
        for (place, plane) in description.planes.iter_mut().zip(&buffer.planes) {
            *place = (plane.offset, plane.stride);
        }
        Ok((description, [buffer.file, notes]))
    }
}

impl Images for BufferAllocator {
    fn image(&self, width: u32, height: u32, format: i32) -> io::Result<HardwareBuffer> {
        let wish = Wish {
            width,
            height,
            layers: 1,
            format: PixelFormat(format),
            usage: BufferUsage::READ_OFTEN,
        };
        let (description, files) = self.allocate(&wish).map_err(io::Error::other)?;
        let shape = ImageShape {
            width,
            height,
            stride: description.pixel_stride(),
            format,
            usage: description.usage,
        };
        Ok(HardwareBuffer::new(
            shape,
            description.identity,
            &description.write(),
            files.map(ParcelFile).into(),
        ))
    }
}

pub(crate) fn dmabuf(description: &Description, file: OwnedFd) -> Dmabuf {
    let planes = &description.planes[..description.plane_count as usize];
    Dmabuf {
        width: description.width,
        height: description.height,
        fourcc: description.fourcc,
        modifier: description.modifier,
        file,
        planes: planes
            .iter()
            .map(|(offset, stride)| rikka_android_desktop::Plane {
                offset: *offset,
                stride: *stride,
            })
            .collect(),
        is_uncached_by_devices: description.is_uncached_by_devices,
    }
}

impl IAllocator for BufferAllocator {
    const INTERFACE_VERSION: i32 = 2;

    fn allocate2(
        &self,
        _: Caller,
        descriptor: Option<BufferDescriptorInfo>,
        count: i32,
    ) -> Result<Option<AllocationResult>> {
        let wish = Wish::new(descriptor)?;
        let mut stride = 0;
        let buffers = (0..count).map(|_| {
            let (description, files) = self.allocate(&wish)?;
            stride = description.pixel_stride() as i32;
            Ok(NativeHandle {
                fds: files.map(ParcelFile).into(),
                ints: description.write().into(),
            })
        });
        let buffers = buffers.collect::<Result<Vec<_>>>()?;
        Ok(Some(AllocationResult { stride, buffers }))
    }

    fn is_supported(&self, _: Caller, descriptor: Option<BufferDescriptorInfo>) -> Result<bool> {
        Ok(Wish::new(descriptor)?.is_supported())
    }

    fn get_i_mapper_library_suffix(&self, _: Caller) -> Result<Option<String>> {
        Ok(Some(HARDWARE.to_owned()))
    }
}
