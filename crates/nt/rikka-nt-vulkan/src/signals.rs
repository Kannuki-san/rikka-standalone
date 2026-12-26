use std::collections::HashMap;
use std::ffi::c_void;
use std::os::fd::{AsRawFd as _, FromRawFd as _, IntoRawFd as _, OwnedFd};

use ash::vk::{self, Handle as _};
use rikka_nt_abi::Handle;
use rikka_nt_graphics::{Held, Shared, SharedFence, SharedSignal};
use rikka_sync::Mutex;

use crate::chain::{Chain, chained};
use crate::device::known;
use crate::instance::{current, result};
use crate::sharing::{Passed, Terms};

type SemaphoreKinds = vk::ExternalSemaphoreHandleTypeFlags;
type FenceKinds = vk::ExternalFenceHandleTypeFlags;

const SEMAPHORES: SemaphoreKinds = SemaphoreKinds::from_raw(
    SemaphoreKinds::OPAQUE_WIN32.as_raw() | SemaphoreKinds::OPAQUE_WIN32_KMT.as_raw(),
);
const FENCE: SemaphoreKinds = SemaphoreKinds::D3D12_FENCE;
const FENCES: FenceKinds =
    FenceKinds::from_raw(FenceKinds::OPAQUE_WIN32.as_raw() | FenceKinds::OPAQUE_WIN32_KMT.as_raw());

#[derive(Debug, Default)]
struct Offer {
    terms: Terms,
    numbered: Option<Held<SharedSignal>>,
}

type Offers = Mutex<Option<HashMap<(vk::Device, u64), Offer>>>;

static OF_SEMAPHORES: Offers = Mutex::new(None);
static OF_FENCES: Offers = Mutex::new(None);

fn hand_out(
    offers: &Offers,
    key: (vk::Device, u64),
    is_numbered: bool,
    file: impl FnOnce() -> Result<i32, vk::Result>,
) -> Result<Handle, vk::Result> {
    let mut offers = offers.lock();
    let offer = offers.get_or_insert_default().entry(key).or_default();
    if is_numbered && let Some(known) = offer.numbered.as_ref().and_then(Held::get) {
        return offer.terms.hand_out(&known, true);
    }
    let file = unsafe { OwnedFd::from_raw_fd(file()?) };
    let shared = Shared::new(|| SharedSignal::new(file));
    let handle = offer.terms.hand_out(&shared, is_numbered)?;
    if is_numbered {
        offer.numbered = Some(shared.hold());
    }
    Ok(handle)
}

fn file_of(passed: &Passed) -> Result<OwnedFd, vk::Result> {
    const INVALID: vk::Result = vk::Result::ERROR_INVALID_EXTERNAL_HANDLE;
    let shared = passed.find::<SharedSignal>().ok_or(INVALID)?;
    shared.file().map_err(|error| {
        tracing::warn!("failed to get shared semaphore: {error}");
        INVALID
    })
}

fn forget(offers: &Offers, key: (vk::Device, u64)) {
    if let Some(offers) = offers.lock().as_mut() {
        offers.remove(&key);
    }
}

fn offer(offers: &Offers, key: (vk::Device, u64), terms: Terms) {
    let numbered = None;
    offers
        .lock()
        .get_or_insert_default()
        .insert(key, Offer { terms, numbered });
}

fn semaphore_of_file(kinds: SemaphoreKinds) -> SemaphoreKinds {
    if kinds.intersects(SEMAPHORES | FENCE) {
        kinds & !SEMAPHORES & !FENCE | SemaphoreKinds::OPAQUE_FD
    } else {
        kinds
    }
}

fn fence_of_file(kinds: FenceKinds) -> FenceKinds {
    if kinds.intersects(FENCES) {
        kinds & !FENCES | FenceKinds::OPAQUE_FD
    } else {
        kinds
    }
}

pub(crate) unsafe extern "C" fn create_semaphore(
    device: vk::Device,
    asked: *const vk::SemaphoreCreateInfo<'_>,
    _allocator: *const c_void,
    semaphore: *mut vk::Semaphore,
) -> vk::Result {
    let Some(device) = known(device) else {
        return vk::Result::ERROR_DEVICE_LOST;
    };
    let create = device.raw.fp_v1_0().create_semaphore;
    let handle = device.raw.handle();
    let next = unsafe { (*asked).p_next };
    if unsafe { chained::<vk::ExportSemaphoreCreateInfo<'_>>(next) }.is_none() {
        let made = unsafe { create(handle, asked, std::ptr::null(), semaphore) };
        if made == vk::Result::SUCCESS && device.shares_signals {
            unsafe { device.fences.made(*semaphore, &*asked) };
        }
        return made;
    }
    let mut asked = unsafe { *asked };
    let mut chain = unsafe { Chain::copy(next) };
    let terms = chain.remove::<vk::ExportSemaphoreWin32HandleInfoKHR<'_>>();
    let mut is_fence = false;
    if let Some(export) = chain.find::<vk::ExportSemaphoreCreateInfo<'_>>() {
        is_fence = export.handle_types.contains(FENCE);
        export.handle_types = semaphore_of_file(export.handle_types);
    }
    asked.p_next = chain.link();
    let mut made = unsafe { create(handle, &raw const asked, std::ptr::null(), semaphore) };
    if made == vk::Result::SUCCESS {
        let semaphore = unsafe { *semaphore };
        device.fences.made(semaphore, &asked);
        if is_fence && let Err(error) = device.fences.offer(&device, semaphore) {
            unsafe { device.raw.destroy_semaphore(semaphore, None) };
            made = error;
        }
    }
    if let Some(terms) = terms.filter(|_| made == vk::Result::SUCCESS) {
        let terms = unsafe { Terms::new((&raw const terms.dw_access).cast(), terms.name) };
        let semaphore = unsafe { *semaphore };
        offer(&OF_SEMAPHORES, (handle, semaphore.as_raw()), terms);
    }
    made
}

pub(crate) unsafe extern "C" fn destroy_semaphore(
    device: vk::Device,
    semaphore: vk::Semaphore,
    _allocator: *const c_void,
) {
    forget(&OF_SEMAPHORES, (device, semaphore.as_raw()));
    if let Some(device) = known(device) {
        if device.shares_signals {
            device.fences.forget(&device.raw, semaphore);
        }
        unsafe { device.raw.destroy_semaphore(semaphore, None) };
    }
}

pub(crate) unsafe extern "C" fn semaphore_handle(
    device: vk::Device,
    asked: *const vk::SemaphoreGetWin32HandleInfoKHR<'_>,
    to: *mut Handle,
) -> vk::Result {
    let asked = unsafe { &*asked };
    let Some(known) = known(device) else {
        return vk::Result::ERROR_DEVICE_LOST;
    };
    let is_numbered = asked.handle_type == SemaphoreKinds::OPAQUE_WIN32_KMT;
    let key = (device, asked.semaphore.as_raw());
    if asked.handle_type == FENCE {
        let shared = known.fences.shared(asked.semaphore);
        let offers = OF_SEMAPHORES.lock();
        let offer = offers.as_ref().and_then(|offers| offers.get(&key));
        let terms = offer.map(|offer| offer.terms.clone()).unwrap_or_default();
        let handle = shared
            .ok_or(vk::Result::ERROR_OUT_OF_HOST_MEMORY)
            .and_then(|shared| terms.hand_out(&shared, false));
        return result(handle.map(|handle| unsafe { *to = handle }));
    }
    let handle = hand_out(&OF_SEMAPHORES, key, is_numbered, || {
        let request = vk::SemaphoreGetFdInfoKHR::default()
            .semaphore(asked.semaphore)
            .handle_type(SemaphoreKinds::OPAQUE_FD);
        unsafe { known.files.semaphore.get_semaphore_fd(&request) }
    });
    result(handle.map(|handle| unsafe { *to = handle }))
}

pub(crate) unsafe extern "C" fn import_semaphore(
    device: vk::Device,
    asked: *const vk::ImportSemaphoreWin32HandleInfoKHR<'_>,
) -> vk::Result {
    let asked = unsafe { &*asked };
    let is_numbered = asked.handle_type == SemaphoreKinds::OPAQUE_WIN32_KMT;
    let done = || {
        let device = known(device).ok_or(vk::Result::ERROR_DEVICE_LOST)?;
        let passed = unsafe { Passed::new(is_numbered, asked.handle as u64, asked.name) };
        if asked.handle_type == FENCE {
            let shared = passed.find::<SharedFence>();
            let shared = shared.ok_or(vk::Result::ERROR_INVALID_EXTERNAL_HANDLE)?;
            return device.fences.import(&device, asked.semaphore, &shared);
        }
        let file = file_of(&passed)?;
        let information = vk::ImportSemaphoreFdInfoKHR::default()
            .semaphore(asked.semaphore)
            .flags(asked.flags)
            .handle_type(SemaphoreKinds::OPAQUE_FD)
            .fd(file.as_raw_fd());
        unsafe { device.files.semaphore.import_semaphore_fd(&information)? };
        let _ = file.into_raw_fd();
        Ok(())
    };
    result(done())
}

pub(crate) unsafe extern "C" fn signal_semaphore(
    device: vk::Device,
    asked: *const vk::SemaphoreSignalInfo<'_>,
) -> vk::Result {
    let Some(device) = known(device) else {
        return vk::Result::ERROR_DEVICE_LOST;
    };
    let asked = unsafe { &*asked };
    let signal = if device.fences.is_used() {
        device.fences.signal(asked.semaphore, asked.value)
    } else {
        None
    };
    if signal.is_some() {
        device.fences.show(asked.semaphore, asked.value);
    }
    let done = unsafe { device.signal_semaphore(asked) };
    if let Some(signal) = signal {
        device.fences.handed_over(&signal);
    }
    done
}

pub(crate) unsafe extern "C" fn semaphore_properties(
    physical: vk::PhysicalDevice,
    asked: *const vk::PhysicalDeviceExternalSemaphoreInfo<'_>,
    to: *mut vk::ExternalSemaphoreProperties<'_>,
) {
    let mut asked = unsafe { *asked };
    let to = unsafe { &mut *to };
    if asked.handle_type == FENCE {
        use vk::ExternalSemaphoreFeatureFlags as Features;
        to.external_semaphore_features = Features::EXPORTABLE | Features::IMPORTABLE;
        to.export_from_imported_handle_types = FENCE;
        to.compatible_handle_types = FENCE;
        return;
    }
    let is_of_windows = asked.handle_type.intersects(SEMAPHORES);
    asked.handle_type = semaphore_of_file(asked.handle_type);
    if let Some(instance) = current() {
        unsafe { instance.get_physical_device_external_semaphore_properties(physical, &asked, to) };
    }
    if is_of_windows {
        let translated = |kinds: SemaphoreKinds| {
            if kinds.contains(SemaphoreKinds::OPAQUE_FD) {
                SEMAPHORES
            } else {
                SemaphoreKinds::empty()
            }
        };
        to.export_from_imported_handle_types = translated(to.export_from_imported_handle_types);
        to.compatible_handle_types = translated(to.compatible_handle_types);
    }
}

pub(crate) unsafe extern "C" fn create_fence(
    device: vk::Device,
    asked: *const vk::FenceCreateInfo<'_>,
    _allocator: *const c_void,
    fence: *mut vk::Fence,
) -> vk::Result {
    let Some(device) = known(device) else {
        return vk::Result::ERROR_DEVICE_LOST;
    };
    let create = device.raw.fp_v1_0().create_fence;
    let handle = device.raw.handle();
    let next = unsafe { (*asked).p_next };
    if unsafe { chained::<vk::ExportFenceCreateInfo<'_>>(next) }.is_none() {
        return unsafe { create(handle, asked, std::ptr::null(), fence) };
    }
    let mut asked = unsafe { *asked };
    let mut chain = unsafe { Chain::copy(next) };
    let terms = chain.remove::<vk::ExportFenceWin32HandleInfoKHR<'_>>();
    if let Some(export) = chain.find::<vk::ExportFenceCreateInfo<'_>>() {
        export.handle_types = fence_of_file(export.handle_types);
    }
    asked.p_next = chain.link();
    let made = unsafe { create(handle, &raw const asked, std::ptr::null(), fence) };
    if let Some(terms) = terms.filter(|_| made == vk::Result::SUCCESS) {
        let terms = unsafe { Terms::new((&raw const terms.dw_access).cast(), terms.name) };
        offer(&OF_FENCES, (handle, unsafe { *fence }.as_raw()), terms);
    }
    made
}

pub(crate) unsafe extern "C" fn destroy_fence(
    device: vk::Device,
    fence: vk::Fence,
    _allocator: *const c_void,
) {
    forget(&OF_FENCES, (device, fence.as_raw()));
    if let Some(device) = known(device) {
        unsafe { device.raw.destroy_fence(fence, None) };
    }
}

pub(crate) unsafe extern "C" fn fence_handle(
    device: vk::Device,
    asked: *const vk::FenceGetWin32HandleInfoKHR<'_>,
    to: *mut Handle,
) -> vk::Result {
    let asked = unsafe { &*asked };
    let Some(known) = known(device) else {
        return vk::Result::ERROR_DEVICE_LOST;
    };
    let is_numbered = asked.handle_type == FenceKinds::OPAQUE_WIN32_KMT;
    let key = (device, asked.fence.as_raw());
    let handle = hand_out(&OF_FENCES, key, is_numbered, || {
        let request = vk::FenceGetFdInfoKHR::default()
            .fence(asked.fence)
            .handle_type(FenceKinds::OPAQUE_FD);
        unsafe { known.files.fence.get_fence_fd(&request) }
    });
    result(handle.map(|handle| unsafe { *to = handle }))
}

pub(crate) unsafe extern "C" fn import_fence(
    device: vk::Device,
    asked: *const vk::ImportFenceWin32HandleInfoKHR<'_>,
) -> vk::Result {
    let asked = unsafe { &*asked };
    let is_numbered = asked.handle_type == FenceKinds::OPAQUE_WIN32_KMT;
    let done = || {
        let device = known(device).ok_or(vk::Result::ERROR_DEVICE_LOST)?;
        let passed = unsafe { Passed::new(is_numbered, asked.handle as u64, asked.name) };
        let file = file_of(&passed)?;
        let information = vk::ImportFenceFdInfoKHR::default()
            .fence(asked.fence)
            .flags(asked.flags)
            .handle_type(FenceKinds::OPAQUE_FD)
            .fd(file.as_raw_fd());
        unsafe { device.files.fence.import_fence_fd(&information)? };
        let _ = file.into_raw_fd();
        Ok(())
    };
    result(done())
}

pub(crate) unsafe extern "C" fn fence_properties(
    physical: vk::PhysicalDevice,
    asked: *const vk::PhysicalDeviceExternalFenceInfo<'_>,
    to: *mut vk::ExternalFenceProperties<'_>,
) {
    let mut asked = unsafe { *asked };
    let to = unsafe { &mut *to };
    let is_of_windows = asked.handle_type.intersects(FENCES);
    asked.handle_type = fence_of_file(asked.handle_type);
    if let Some(instance) = current() {
        unsafe { instance.get_physical_device_external_fence_properties(physical, &asked, to) };
    }
    if is_of_windows {
        let translated = |kinds: FenceKinds| {
            if kinds.contains(FenceKinds::OPAQUE_FD) {
                FENCES
            } else {
                FenceKinds::empty()
            }
        };
        to.export_from_imported_handle_types = translated(to.export_from_imported_handle_types);
        to.compatible_handle_types = translated(to.compatible_handle_types);
    }
}
