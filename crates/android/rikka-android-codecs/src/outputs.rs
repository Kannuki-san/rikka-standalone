use std::collections::HashMap;
use std::os::fd::{AsFd as _, BorrowedFd, OwnedFd};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use rikka_android_binder::{Error, Result};
use rikka_android_gralloc::{Description, PixelFormat};
use rikka_android_interfaces::android::hardware::media::c2::IGraphicBufferAllocatorProxy;
use rikka_android_interfaces::android::hardware::media::c2::i_component::GbAllocator;
use rikka_android_interfaces::android::hardware::media::c2::i_graphic_buffer_allocator::Description as Wish;
use rikka_android_interfaces::android::hardware::media::c2::status::{BLOCKING, TIMED_OUT};
use rikka_android_types::HardwareBuffer;
use rikka_gpu::{SharedMemory, StoredPlane, VideoStore};
use rikka_sync::Mutex;
use rikka_worker::wait_readable;

use crate::failure::{corrupted, not_ready};
use crate::graphics::Images;
use crate::interface::Settings;
use crate::params::BLOCK_POOLS;

const FIRST_OUTLET: u64 = 16;
const DECODED_INTO: i64 = 1 << 22;
const MOST_KNOWN: usize = 64;
const FENCE_PATIENCE: Duration = Duration::from_secs(4);

#[derive(Clone)]
pub(crate) enum Outlet {
    Screen {
        may_ask: Arc<OwnedFd>,
        allocator: IGraphicBufferAllocatorProxy,
    },
    Program(Arc<dyn Images>),
}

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

pub(crate) enum Offer<T> {
    Here(T),
    Full,
    Refused,
}

pub(crate) struct Claim(Option<(IGraphicBufferAllocatorProxy, i64)>);

impl Claim {
    pub(crate) fn keep(mut self) {
        self.0 = None;
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        if let Some((allocator, identity)) = &self.0
            && let Err(error) = allocator.deallocate(identity)
        {
            tracing::debug!(%error, "failed to return a buffer");
        }
    }
}

pub(crate) struct Place {
    pub(crate) buffer: HardwareBuffer,
    pub(crate) claim: Claim,
    pub(crate) memory: Arc<SharedMemory>,
    pub(crate) planes: [StoredPlane; 2],
}

impl Outlet {
    pub(crate) fn may_ask(&self) -> Option<BorrowedFd<'_>> {
        match self {
            Self::Screen { may_ask, .. } => Some(may_ask.as_fd()),
            Self::Program(_) => None,
        }
    }

    fn buffer(
        &self,
        [width, height]: [u32; 2],
        format: PixelFormat,
    ) -> Result<Offer<(HardwareBuffer, Claim)>> {
        let (may_ask, allocator) = match self {
            Self::Screen { may_ask, allocator } => (may_ask, allocator),
            Self::Program(images) => {
                let image = images.image(width, height, format.0)?;
                return Ok(Offer::Here((image, Claim(None))));
            }
        };
        if !wait_readable(may_ask.as_fd(), Some(Instant::now()))? {
            return Ok(Offer::Full);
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
            }) => return Ok(Offer::Refused),
            Err(error) => return Err(error),
        };
        let buffer = allocation.buffer.ok_or(Error::Parcel)?;
        let claim = Claim(Some((allocator.clone(), buffer.identity() as i64)));
        if let Some(fence) = &allocation.fence
            && !wait_readable(fence.0.as_fd(), Some(Instant::now() + FENCE_PATIENCE))?
        {
            return Err(corrupted("nobody finishes with a buffer"));
        }
        Ok(Offer::Here((buffer, claim)))
    }
}

type Imported = (Arc<SharedMemory>, [StoredPlane; 2]);

#[derive(Default)]
pub(crate) struct Places {
    shape: Option<([u32; 2], PixelFormat)>,
    known: HashMap<u64, Imported>,
}

impl Places {
    pub(crate) fn next(
        &mut self,
        outlet: &Outlet,
        store: &VideoStore,
        size: [u32; 2],
        is_deep: bool,
    ) -> Result<Offer<Place>> {
        let format = match is_deep {
            true => PixelFormat::YCBCR_P010,
            false => PixelFormat::YCBCR_420_888,
        };
        let size = size.map(|side| side.next_multiple_of(2));
        let (buffer, claim) = match outlet.buffer(size, format)? {
            Offer::Here(found) => found,
            Offer::Full => return Ok(Offer::Full),
            Offer::Refused => return Ok(Offer::Refused),
        };
        let (memory, planes) = match outlet {
            Outlet::Screen { .. } => self.imported(store, &buffer, (size, format))?,
            Outlet::Program(_) => import(store, &buffer, format)?,
        };
        Ok(Offer::Here(Place {
            buffer,
            claim,
            memory,
            planes,
        }))
    }

    fn imported(
        &mut self,
        store: &VideoStore,
        buffer: &HardwareBuffer,
        shape: ([u32; 2], PixelFormat),
    ) -> Result<Imported> {
        if self.shape != Some(shape) || self.known.len() >= MOST_KNOWN {
            self.known.clear();
            self.shape = Some(shape);
        }
        let identity = buffer.identity();
        if let Some(known) = self.known.get(&identity) {
            return Ok(known.clone());
        }
        let made = import(store, buffer, shape.1)?;
        self.known.insert(identity, made.clone());
        Ok(made)
    }
}

fn import(store: &VideoStore, buffer: &HardwareBuffer, format: PixelFormat) -> Result<Imported> {
    let description = Description::read(buffer.numbers())
        .filter(|description| Some(description.fourcc) == format.fourcc())
        .ok_or_else(|| corrupted("buffer is laid out in another way"))?;
    let [luma, chroma, ..] = description.planes;
    let planes = [luma, chroma].map(|(offset, stride)| StoredPlane { offset, stride });
    let file = buffer.files().first().ok_or(Error::Parcel)?;
    let memory = store.import(file.0.as_fd()).map_err(not_ready)?;
    Ok((memory, planes))
}
