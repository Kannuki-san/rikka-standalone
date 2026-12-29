use std::collections::HashMap;
use std::sync::LazyLock;

use rikka_nt_kernel::subsystem::User;
use rikka_sync::Mutex;
use rikka_vulkan::vk;

use super::caught::{resource_behind, view_made_by};
use super::object::Object;
use super::{Failure, cuda};
use crate::driver::fields::Address;
use crate::driver::immediate::resource::dimension;
use crate::driver::immediate::view::{CreateView, Seen, ShaderView};
use crate::driver::state::sampler_key;
use crate::gpu::Device;
use crate::gpu::cuda::Known;

const CREATE_READING_VIEW: usize = 7;
const CREATE_CHANGING_VIEW: usize = 8;
const CREATE_SAMPLER: usize = 23;

/// An object of the runtime made for the program, and its number.
#[derive(Clone, Copy, Debug)]
pub struct Made {
    pub object: u64,
    pub number: u32,
}

/// An object of the runtime made for the program, and its number of 64 bits.
#[derive(Clone, Copy, Debug)]
pub struct LongMade {
    pub object: u64,
    pub number: u64,
}

#[derive(Debug, Default)]
struct Numbered {
    images: HashMap<u32, vk::ImageView>,
    samplers: Vec<vk::Sampler>,
}

static NUMBERED: LazyLock<Mutex<Numbered>> = LazyLock::new(Mutex::default);

fn image_of(view: &ShaderView) -> Result<Option<vk::ImageView>, Failure> {
    let Seen::Image { view, .. } = &view.seen else {
        return Ok(None);
    };
    let device = Device::current().ok_or(Failure::Unsupported)?;
    Ok(Some(view.get(device)?))
}

fn create_view(
    device: u64,
    method: usize,
    resource: u64,
    description: u64,
) -> Result<(u64, &'static ShaderView), Failure> {
    let device = Object::new(device)?;
    let mut object = 0u64;
    let to = std::ptr::from_mut(&mut object);
    let view = view_made_by(|| device.try_call(method, &[resource, description, to as u64]))?;
    Ok((unsafe { to.read_volatile() }, view))
}

/// Makes a view for shaders to read. Views of buffers have no number.
pub fn create_reading_view(device: u64, resource: u64, description: u64) -> Result<Made, Failure> {
    let cuda = cuda()?;
    let (object, view) = create_view(device, CREATE_READING_VIEW, resource, description)?;
    let number = image_of(view)?.map_or(0, |view| {
        let number = cuda.number(Known::Image(view));
        NUMBERED.lock().images.insert(number, view);
        number
    });
    Ok(Made { object, number })
}

/// Makes a view for shaders to change, whose number kernels take as it is.
pub fn create_changing_view(device: u64, resource: u64, description: u64) -> Result<Made, Failure> {
    let cuda = cuda()?;
    let (object, view) = create_view(device, CREATE_CHANGING_VIEW, resource, description)?;
    let number = image_of(view)?.map_or(0, |view| cuda.number(Known::Surface(view)));
    Ok(Made { object, number })
}

fn sampler_described(description: u64) -> Result<vk::Sampler, Failure> {
    let words = User::<[u32; 13]>::new(description).read()?;
    let device = Device::current().ok_or(Failure::Unsupported)?;
    Ok(device.sampler(&sampler_key(&words))?)
}

pub fn create_sampler(device: u64, description: u64) -> Result<Made, Failure> {
    let sampler = sampler_described(description)?;
    let mut object = 0u64;
    let to = std::ptr::from_mut(&mut object);
    Object::new(device)?.try_call(CREATE_SAMPLER, &[description, to as u64])?;
    let samplers = &mut NUMBERED.lock().samplers;
    let known = samplers.iter().position(|known| *known == sampler);
    let index = known.unwrap_or_else(|| {
        samplers.push(sampler);
        samplers.len() - 1
    });
    Ok(Made {
        object: unsafe { to.read_volatile() },
        number: index as u32 + 1,
    })
}

/// The number of an image together with a sampler, from their own.
pub fn texture_of(image: u32, sampler: u32) -> Result<u32, Failure> {
    let numbered = NUMBERED.lock();
    let image = numbered.images.get(&image);
    let sampler = (sampler as usize)
        .checked_sub(1)
        .and_then(|index| numbered.samplers.get(index));
    let (Some(image), Some(sampler)) = (image, sampler) else {
        return Err(Failure::Invalid);
    };
    Ok(cuda()?.number(Known::Texture(*image, *sampler)))
}

fn create_long(
    device: u64,
    method: usize,
    resource: u64,
    description: u64,
    known: impl FnOnce(vk::ImageView) -> Known,
) -> Result<LongMade, Failure> {
    let cuda = cuda()?;
    let (object, view) = create_view(device, method, resource, description)?;
    let number = image_of(view)?.map_or(0, |view| cuda.long_number(known(view)));
    Ok(LongMade { object, number })
}

/// Makes a view kernels read with a sampler, and returns the sampler as well.
pub fn create_long_texture(
    device: u64,
    resource: u64,
    image: u64,
    sampler: u64,
) -> Result<(LongMade, u64), Failure> {
    let raw = sampler_described(sampler)?;
    let made = create_long(device, CREATE_READING_VIEW, resource, image, |view| {
        Known::Texture(view, raw)
    })?;
    Ok((made, create_sampler(device, sampler)?.object))
}

/// Makes a view kernels read without a sampler.
pub fn create_long_image(device: u64, resource: u64, image: u64) -> Result<LongMade, Failure> {
    create_long(device, CREATE_READING_VIEW, resource, image, Known::Image)
}

/// Makes a view kernels change.
pub fn create_long_surface(device: u64, resource: u64, image: u64) -> Result<LongMade, Failure> {
    create_long(
        device,
        CREATE_CHANGING_VIEW,
        resource,
        image,
        Known::Surface,
    )
}

/// Where a resource lies for the processor, and how long it is.
pub fn place_of(resource: u64) -> Result<(u64, u64), Failure> {
    let cuda = cuda()?;
    let resource = resource_behind(resource)?;
    if let Some(place) = resource.buffer() {
        return Ok((place.address, resource.len));
    }
    let texture = resource.texture().ok_or(Failure::Invalid)?;
    let first = CreateView {
        resource: Address(0),
        format: texture.number,
        dimension: texture.dimension,
        words: match texture.dimension {
            dimension::PLANE | dimension::LINE => [0, 0, 1, 1],
            _ => [0, 1, 0, 1],
        },
    };
    let device = Device::current().ok_or(Failure::Unsupported)?;
    let view = ShaderView::reading(device, resource, &first, 0)?;
    let place = image_of(&view).map(|image| image.map(|image| cuda.place(image)));
    view.destroy(device);
    Ok(place?.ok_or(Failure::Invalid)??)
}
