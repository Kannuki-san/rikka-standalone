use std::cell::Cell;
use std::collections::HashMap;
use std::sync::LazyLock;

use ash::vk;
use rikka_nt_kernel::subsystem::User;
use rikka_sync::Mutex;
use smallvec::SmallVec;

use super::descriptor::{self, Place};
use super::heap::Resource;
use crate::driver::cubin::Failure;
use crate::gpu::cuda::{Cuda, Known};
use crate::gpu::{Descriptor, Device};

type Bytes = SmallVec<[u8; 16]>;
type Remembered<K, T> = LazyLock<Mutex<HashMap<K, T>>>;

static VIEWS: Remembered<(vk::DescriptorType, Bytes), vk::ImageView> =
    LazyLock::new(Mutex::default);
static SAMPLERS: Remembered<Bytes, vk::Sampler> = LazyLock::new(Mutex::default);

pub(super) fn remembers() -> bool {
    Cuda::current().is_some()
}

pub(super) fn remember(kind: vk::DescriptorType, descriptor: &Descriptor, view: vk::ImageView) {
    let bytes = Bytes::from_slice(descriptor.bytes());
    VIEWS.lock().insert((kind, bytes), view);
}

pub(super) fn remember_sampler(descriptor: &Descriptor, sampler: vk::Sampler) {
    let bytes = Bytes::from_slice(descriptor.bytes());
    SAMPLERS.lock().insert(bytes, sampler);
}

pub(super) fn forget(views: &[vk::ImageView]) {
    if !views.is_empty() && Cuda::current().is_some() {
        VIEWS.lock().retain(|_, view| !views.contains(view));
    }
}

fn bytes_at(handle: u64, kind: vk::DescriptorType) -> Result<&'static [u8], Failure> {
    let device = Device::current().ok_or(Failure::Unsupported)?;
    let place = Place::of(handle).ok_or(Failure::Invalid)?;
    Ok(place.bytes(descriptor::len_of(device, kind)))
}

fn view_at(handle: u64, kind: vk::DescriptorType) -> Result<vk::ImageView, Failure> {
    let key = (kind, Bytes::from_slice(bytes_at(handle, kind)?));
    VIEWS.lock().get(&key).copied().ok_or(Failure::Invalid)
}

fn cuda() -> Result<&'static Cuda, Failure> {
    Cuda::current().ok_or(Failure::Unsupported)
}

fn sampler_at(handle: u64) -> Result<vk::Sampler, Failure> {
    let bytes = Bytes::from_slice(bytes_at(handle, vk::DescriptorType::SAMPLER)?);
    let known = SAMPLERS.lock().get(&bytes).copied();
    known.ok_or(Failure::Invalid)
}

fn image(handle: u64) -> Result<Known, Failure> {
    view_at(handle, vk::DescriptorType::SAMPLED_IMAGE).map(Known::Image)
}

fn surface(handle: u64) -> Result<Known, Failure> {
    view_at(handle, vk::DescriptorType::STORAGE_IMAGE).map(Known::Surface)
}

fn texture(image: u64, sampler: u64) -> Result<Known, Failure> {
    let view = view_at(image, vk::DescriptorType::SAMPLED_IMAGE)?;
    Ok(Known::Texture(view, sampler_at(sampler)?))
}

/// The number of an image together with a sampler.
pub fn texture_number(image: u64, sampler: u64) -> Result<u32, Failure> {
    Ok(cuda()?.number(texture(image, sampler)?))
}

/// The same of 64 bits.
pub fn texture_number_of_long(image: u64, sampler: u64) -> Result<u64, Failure> {
    Ok(cuda()?.long_number(texture(image, sampler)?))
}

/// The number of an image kernels change.
pub fn surface_number(handle: u64) -> Result<u32, Failure> {
    Ok(cuda()?.number(surface(handle)?))
}

/// What a descriptor on its own is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Surface,
    Image,
}

/// The number of 64 bits of a descriptor on its own.
pub fn independent_number(kind: Kind, handle: u64) -> Result<u64, Failure> {
    let known = match kind {
        Kind::Surface => surface(handle)?,
        Kind::Image => image(handle)?,
    };
    Ok(cuda()?.long_number(known))
}

/// `NVAPI_UAV_INFO`: the number of a view shaders change, and where the memory
/// behind it lies.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct ShownSurface {
    pub word: u32,
    pub number: u32,
    pub start: u64,
    pub len: u64,
}

unsafe impl rikka_nt_abi::Plain for ShownSurface {}

thread_local! {
    static CAPTURE: Cell<Option<User<ShownSurface>>> = const { Cell::new(None) };
}

/// Has the next view the thread makes for shaders to change described at `to`.
pub fn capture_surface(to: User<ShownSurface>) -> Result<(), Failure> {
    cuda()?;
    CAPTURE.set(Some(to));
    Ok(())
}

pub(super) fn tell(resource: Option<&Resource>, handle: u64) {
    let Some(to) = CAPTURE.take() else {
        return;
    };
    let describe = || -> Result<ShownSurface, Failure> {
        let word = to.read()?.word;
        if let Some(bytes) = resource.and_then(Resource::bytes) {
            return Ok(ShownSurface {
                word,
                number: 0,
                start: bytes.address,
                len: bytes.len,
            });
        }
        let cuda = cuda()?;
        let view = view_at(handle, vk::DescriptorType::STORAGE_IMAGE)?;
        let (start, len) = cuda.place(view)?;
        Ok(ShownSurface {
            word,
            number: cuda.number(Known::Surface(view)),
            start,
            len,
        })
    };
    let told = describe().and_then(|surface| Ok(to.write(surface)?));
    if let Err(failure) = told {
        tracing::error!(?failure, "failed to describe view");
    }
}
