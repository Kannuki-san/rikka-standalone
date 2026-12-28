use std::ffi::c_void;

use ash::vk;
use rikka_nt_abi::Handle;
use rikka_nt_graphics::{ImageDescription, Shareable, Shared};

use crate::chain::{Chain, chained};
use crate::device::known;
use crate::guests;
use crate::instance::{current, result};

type MemoryKinds = vk::ExternalMemoryHandleTypeFlags;

const OF_VULKAN: MemoryKinds = MemoryKinds::from_raw(
    MemoryKinds::OPAQUE_WIN32.as_raw() | MemoryKinds::OPAQUE_WIN32_KMT.as_raw(),
);
const OF_DIRECT3D: MemoryKinds = MemoryKinds::from_raw(
    MemoryKinds::D3D11_TEXTURE.as_raw() | MemoryKinds::D3D11_TEXTURE_KMT.as_raw(),
);
const OF_WINDOWS: MemoryKinds = MemoryKinds::from_raw(
    OF_VULKAN.as_raw()
        | OF_DIRECT3D.as_raw()
        | MemoryKinds::D3D12_HEAP.as_raw()
        | MemoryKinds::D3D12_RESOURCE.as_raw(),
);

pub(crate) fn is_numbered(kind: MemoryKinds) -> bool {
    kind.intersects(MemoryKinds::OPAQUE_WIN32_KMT | MemoryKinds::D3D11_TEXTURE_KMT)
}

pub(crate) fn is_of_direct3d(kind: MemoryKinds) -> bool {
    kind.intersects(OF_DIRECT3D | MemoryKinds::D3D12_RESOURCE)
}

pub(crate) fn of_file(kinds: MemoryKinds) -> MemoryKinds {
    let others = kinds & !OF_WINDOWS;
    if kinds.intersects(OF_WINDOWS) {
        others | MemoryKinds::OPAQUE_FD
    } else {
        others
    }
}

pub(crate) enum Passed {
    Handle(Handle),
    Number(u32),
    Name(String),
}

unsafe fn text(at: *const u16) -> Option<String> {
    if at.is_null() {
        return None;
    }
    let len = (0..).take_while(|index| unsafe { at.add(*index).read_unaligned() } != 0);
    let units: Vec<_> = len
        .map(|index| unsafe { at.add(index).read_unaligned() })
        .collect();
    Some(String::from_utf16_lossy(&units))
}

impl Passed {
    pub(crate) unsafe fn new(is_numbered: bool, handle: u64, name: *const u16) -> Self {
        match unsafe { text(name) } {
            _ if is_numbered => Self::Number(handle as u32),
            Some(name) if handle == 0 => Self::Name(name),
            _ => Self::Handle(Handle(handle)),
        }
    }

    pub(crate) fn find<T: Shareable>(&self) -> Option<Shared<T>> {
        match self {
            Self::Handle(handle) => Shared::from_handle(*handle),
            Self::Number(number) => Shared::from_number(*number),
            Self::Name(name) => Shared::named(name),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Terms {
    access: u32,
    name: Option<String>,
}

impl Terms {
    pub(crate) unsafe fn new(access: *const u32, name: *const u16) -> Self {
        Self {
            access: unsafe { access.read() },
            name: unsafe { text(name) },
        }
    }

    pub(crate) fn hand_out<T: Shareable>(
        &self,
        shared: &Shared<T>,
        is_numbered: bool,
    ) -> Result<Handle, vk::Result> {
        if is_numbered {
            return Ok(Handle(shared.number().into()));
        }
        match &self.name {
            None => Ok(shared.open(self.access)),
            Some(name) => shared.open_named(name, self.access).map_err(|status| {
                tracing::warn!(%status, name, "failed to name shared object");
                vk::Result::ERROR_OUT_OF_HOST_MEMORY
            }),
        }
    }
}

pub(crate) unsafe extern "C" fn create_buffer(
    device: vk::Device,
    asked: *const vk::BufferCreateInfo<'_>,
    _allocator: *const c_void,
    buffer: *mut vk::Buffer,
) -> vk::Result {
    let Some(device) = known(device) else {
        return vk::Result::ERROR_DEVICE_LOST;
    };
    let create = device.raw.fp_v1_0().create_buffer;
    let handle = device.raw.handle();
    let next = unsafe { (*asked).p_next };
    if unsafe { chained::<vk::ExternalMemoryBufferCreateInfo<'_>>(next) }.is_none() {
        return unsafe { create(handle, asked, std::ptr::null(), buffer) };
    }
    let mut asked = unsafe { *asked };
    let mut chain = unsafe { Chain::copy(next) };
    if let Some(external) = chain.find::<vk::ExternalMemoryBufferCreateInfo<'_>>() {
        external.handle_types = of_file(external.handle_types);
    }
    asked.p_next = chain.link();
    unsafe { create(handle, &raw const asked, std::ptr::null(), buffer) }
}

pub(crate) unsafe extern "C" fn create_image(
    device: vk::Device,
    asked: *const vk::ImageCreateInfo<'_>,
    _allocator: *const c_void,
    image: *mut vk::Image,
) -> vk::Result {
    let Some(device) = known(device) else {
        return vk::Result::ERROR_DEVICE_LOST;
    };
    let create = device.raw.fp_v1_0().create_image;
    let handle = device.raw.handle();
    let next = unsafe { (*asked).p_next };
    let of_swapchain = unsafe { chained::<vk::ImageSwapchainCreateInfoKHR<'_>>(next) };
    if let Some(given) = of_swapchain.filter(|given| !vk::Handle::is_null(given.swapchain)) {
        let made = guests::create(&device, unsafe { &*asked }, given.swapchain);
        return result(made.map(|made| unsafe { *image = made }));
    }
    if unsafe { chained::<vk::ExternalMemoryImageCreateInfo<'_>>(next) }.is_none() {
        return unsafe { create(handle, asked, std::ptr::null(), image) };
    }
    let mut asked = unsafe { *asked };
    let mut chain = unsafe { Chain::copy(next) };
    let mut is_texture = false;
    if let Some(external) = chain.find::<vk::ExternalMemoryImageCreateInfo<'_>>() {
        is_texture = is_of_direct3d(external.handle_types);
        external.handle_types = of_file(external.handle_types);
    }
    asked.p_next = chain.link();
    let made = unsafe { create(handle, &raw const asked, std::ptr::null(), image) };
    if made == vk::Result::SUCCESS
        && is_texture
        && let Some(description) = ImageDescription::new(&asked)
    {
        let image = unsafe { *image };
        device.images.lock().insert(image, description);
    }
    made
}

pub(crate) unsafe extern "C" fn destroy_image(
    device: vk::Device,
    image: vk::Image,
    _allocator: *const c_void,
) {
    if let Some(device) = known(device) {
        device.images.lock().remove(&image);
        let memory = device.guests.lock().remove(&image);
        unsafe {
            device.raw.destroy_image(image, None);
            if let Some(memory) = memory {
                device.raw.free_memory(memory, None);
            }
        }
    }
}

fn translate(kind: MemoryKinds, is_exported: bool, found: &mut vk::ExternalMemoryProperties) {
    use vk::ExternalMemoryFeatureFlags as Features;
    if !kind.intersects(OF_WINDOWS) {
        return;
    }
    let is_shared = |kinds: MemoryKinds| kinds.contains(MemoryKinds::OPAQUE_FD);
    if kind.intersects(OF_VULKAN) {
        let translated = |kinds| {
            if is_shared(kinds) {
                OF_VULKAN
            } else {
                MemoryKinds::empty()
            }
        };
        let exported = found.export_from_imported_handle_types;
        found.export_from_imported_handle_types = translated(exported);
        found.compatible_handle_types = translated(found.compatible_handle_types);
        return;
    }
    let is_usable = found
        .external_memory_features
        .contains(Features::IMPORTABLE);
    *found = if is_usable {
        let compatible = if kind.intersects(OF_DIRECT3D) {
            OF_DIRECT3D
        } else {
            kind
        };
        let features = match (kind, is_exported) {
            (MemoryKinds::D3D12_HEAP, _) => Features::IMPORTABLE,
            (_, false) => Features::IMPORTABLE | Features::DEDICATED_ONLY,
            (_, true) => Features::IMPORTABLE | Features::EXPORTABLE | Features::DEDICATED_ONLY,
        };
        vk::ExternalMemoryProperties {
            external_memory_features: features,
            export_from_imported_handle_types: compatible,
            compatible_handle_types: compatible,
        }
    } else {
        vk::ExternalMemoryProperties::default()
    };
}

pub(crate) unsafe extern "C" fn buffer_properties(
    physical: vk::PhysicalDevice,
    asked: *const vk::PhysicalDeviceExternalBufferInfo<'_>,
    to: *mut vk::ExternalBufferProperties<'_>,
) {
    let mut asked = unsafe { *asked };
    let to = unsafe { &mut *to };
    let kind = asked.handle_type;
    asked.handle_type = of_file(kind);
    if let Some(instance) = current() {
        unsafe { instance.get_physical_device_external_buffer_properties(physical, &asked, to) };
    }
    if kind.intersects(OF_DIRECT3D) {
        to.external_memory_properties = vk::ExternalMemoryProperties::default();
    }
    translate(kind, false, &mut to.external_memory_properties);
}

pub(crate) unsafe extern "C" fn image_properties(
    physical: vk::PhysicalDevice,
    asked: *const vk::PhysicalDeviceImageFormatInfo2<'_>,
    to: *mut vk::ImageFormatProperties2<'_>,
) -> vk::Result {
    let Some(instance) = current() else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let mut asked = unsafe { *asked };
    let mut chain = unsafe { Chain::copy(asked.p_next) };
    let mut kind = MemoryKinds::empty();
    if let Some(external) = chain.find::<vk::PhysicalDeviceExternalImageFormatInfo<'_>>() {
        kind = external.handle_type;
        external.handle_type = of_file(kind);
    }
    asked.p_next = chain.link();
    let to = unsafe { &mut *to };
    let found =
        unsafe { instance.get_physical_device_image_format_properties2(physical, &asked, to) };
    let next = to.p_next.cast_const();
    if let Some(external) = unsafe { chained::<vk::ExternalImageFormatProperties<'_>>(next) } {
        let is_exported = ImageDescription::new(
            &vk::ImageCreateInfo::default()
                .image_type(asked.ty)
                .format(asked.format)
                .tiling(asked.tiling)
                .usage(asked.usage)
                .samples(vk::SampleCountFlags::TYPE_1),
        )
        .is_some();
        translate(kind, is_exported, &mut external.external_memory_properties);
    }
    crate::instance::result(found)
}
