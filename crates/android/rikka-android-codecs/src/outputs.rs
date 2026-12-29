use std::collections::HashMap;
use std::os::fd::{AsFd as _, BorrowedFd, OwnedFd};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use rikka_android_binder::{Error, Result};
use rikka_android_gralloc::{Description, PixelFormat};
use rikka_android_interfaces::android::hardware::media::c2::IGraphicBufferAllocatorProxy;
use rikka_android_interfaces::android::hardware::media::c2::i_component::GbAllocator;
use rikka_android_interfaces::android::hardware::media::c2::i_graphic_buffer_allocator::Description as Wish;
use rikka_android_interfaces::android::hardware::media::c2::status::{BLOCKING, TIMED_OUT};
use rikka_android_types::HardwareBuffer;
use rikka_gpu::{SharedMemory, StoredPlane, VideoStore};
use rikka_sync::Mutex;
use rustix::event::{PollFd, PollFlags, Timespec, poll};

use crate::failure::{corrupted, not_ready};
use crate::graphics::Images;
use crate::interface::Settings;
use crate::params::BLOCK_POOLS;

const FIRST_OUTLET: u64 = 16;
const DECODED_INTO: i64 = 1 << 22;
const MOST_KNOWN: usize = 64;
const AT_ONCE: Timespec = Timespec {
    tv_sec: 0,
    tv_nsec: 0,
};
const FENCE_PATIENCE: Timespec = Timespec {
    tv_sec: 4,
    tv_nsec: 0,
};

/// Where the pictures of a component go.
#[derive(Clone)]
pub(crate) enum Outlet {
    Screen {
        may_ask: Arc<OwnedFd>,
        allocator: IGraphicBufferAllocatorProxy,
    },
    Program(Arc<dyn Images>),
}

/// Where the pictures of a component may go, by numbers that apps choose with.
pub(crate) struct Outlets {
    known: Mutex<HashMap<u64, Outlet>>,
    next: AtomicU64,
    images: Arc<dyn Images>,
}

impl Outlets {
    pub(crate) fn new(images: Arc<dyn Images>) -> Self {
        Self {
            known: Mutex::default(),
            next: AtomicU64::new(FIRST_OUTLET),
            images,
        }
    }

    pub(crate) fn add(&self, allocator: Option<GbAllocator>) -> Result<u64> {
        let outlet = match allocator {
            Some(allocator) => Outlet::Screen {
                may_ask: Arc::new(allocator.waitable_fd.ok_or(Error::Parcel)?.0),
                allocator: IGraphicBufferAllocatorProxy(allocator.igba.ok_or(Error::Parcel)?),
            },
            None => Outlet::Program(Arc::clone(&self.images)),
        };
        let number = self.next.fetch_add(1, Ordering::Relaxed);
        self.known.lock().insert(number, outlet);
        Ok(number)
    }

    pub(crate) fn remove(&self, number: u64) {
        self.known.lock().remove(&number);
    }

    pub(crate) fn clear(&self) {
        self.known.lock().clear();
    }

    pub(crate) fn chosen(&self, settings: &Settings) -> Outlet {
        let chosen = settings.get(BLOCK_POOLS).and_then(|param| {
            let [low, high] = *param.words.first_chunk()?;
            let number = u64::from(low) | u64::from(high) << 32;
            self.known.lock().get(&number).cloned()
        });
        chosen.unwrap_or_else(|| Outlet::Program(Arc::clone(&self.images)))
    }
}

pub(crate) struct Place {
    pub(crate) buffer: HardwareBuffer,
    pub(crate) memory: Arc<SharedMemory>,
    pub(crate) planes: [StoredPlane; 2],
}

fn is_readable(file: &OwnedFd, patience: &Timespec) -> Result<bool> {
    let mut waiting = [PollFd::new(file, PollFlags::IN)];
    let ready = poll(&mut waiting, Some(patience)).map_err(std::io::Error::from)?;
    Ok(ready > 0)
}

impl Outlet {
    /// Becomes readable once a buffer may be had, if one may have to be waited
    /// for.
    pub(crate) fn may_ask(&self) -> Option<BorrowedFd<'_>> {
        match self {
            Self::Screen { may_ask, .. } => Some(may_ask.as_fd()),
            Self::Program(_) => None,
        }
    }

    /// A buffer to decode into, or nothing if none is free.
    fn buffer(
        &self,
        [width, height]: [u32; 2],
        format: PixelFormat,
    ) -> Result<Option<HardwareBuffer>> {
        let (may_ask, allocator) = match self {
            Self::Screen { may_ask, allocator } => (may_ask, allocator),
            Self::Program(images) => {
                return Ok(Some(images.image(width, height, format.0)?));
            }
        };
        if !is_readable(may_ask, &AT_ONCE)? {
            return Ok(None);
        }
        let wish = Wish {
            width: width as i32,
            height: height as i32,
            format: format.0,
            usage: DECODED_INTO,
        };
        let allocation = match allocator.allocate(&Some(wish)) {
            Ok(allocation) => allocation.ok_or(Error::Parcel)?,
            Err(Error::Exception {
                code: BLOCKING | TIMED_OUT,
                ..
            }) => return Ok(None),
            Err(error) => return Err(error),
        };
        if let Some(fence) = &allocation.fence
            && !is_readable(&fence.0, &FENCE_PATIENCE)?
        {
            return Err(corrupted("nobody finishes with a buffer"));
        }
        Ok(allocation.buffer)
    }

    /// Returns a buffer that was not sent to anyone.
    pub(crate) fn give_back(&self, buffer: &HardwareBuffer) {
        if let Self::Screen { allocator, .. } = self
            && let Err(error) = allocator.deallocate(&(buffer.identity() as i64))
        {
            tracing::debug!(%error, "failed to return a buffer");
        }
    }
}

/// The memory of buffers that are used again and again.
#[derive(Default)]
pub(crate) struct Places(HashMap<u64, (Arc<SharedMemory>, [StoredPlane; 2])>);

impl Places {
    pub(crate) fn next(
        &mut self,
        outlet: &Outlet,
        store: &VideoStore,
        size: [u32; 2],
        is_deep: bool,
    ) -> Result<Option<Place>> {
        let format = match is_deep {
            true => PixelFormat::YCBCR_P010,
            false => PixelFormat::YCBCR_420_888,
        };
        let Some(buffer) = outlet.buffer(size.map(|side| side.next_multiple_of(2)), format)? else {
            return Ok(None);
        };
        let identity = buffer.identity();
        if !self.0.contains_key(&identity) {
            if self.0.len() >= MOST_KNOWN {
                self.0.clear();
            }
            self.0.insert(identity, import(store, &buffer, format)?);
        }
        let (memory, planes) = &self.0[&identity];
        Ok(Some(Place {
            buffer,
            memory: Arc::clone(memory),
            planes: *planes,
        }))
    }
}

fn import(
    store: &VideoStore,
    buffer: &HardwareBuffer,
    format: PixelFormat,
) -> Result<(Arc<SharedMemory>, [StoredPlane; 2])> {
    let description = Description::read(buffer.numbers())
        .filter(|description| Some(description.fourcc) == format.fourcc())
        .ok_or_else(|| corrupted("buffer is laid out in another way"))?;
    let [luma, chroma, ..] = description.planes;
    let planes = [luma, chroma].map(|(offset, stride)| StoredPlane { offset, stride });
    let file = buffer.files().first().ok_or(Error::Parcel)?;
    let memory = store.import(file.0.as_fd()).map_err(not_ready)?;
    Ok((memory, planes))
}
