use std::collections::HashMap;
use std::ffi::c_void;
use std::os::fd::{FromRawFd as _, IntoRawFd as _, OwnedFd};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ash::vk;
use rikka_nt_abi::Handle;
use rikka_nt_graphics::{Backing, Held, ImageDescription, Shared, SharedMemory};
use rikka_nt_kernel::subsystem::{release, reserve};
use rikka_sync::Mutex;

use crate::chain::Chain;
use crate::device::{Device, Placing, known};
use crate::instance::result;
use crate::sharing::{Passed, Terms, is_numbered, is_of_direct3d, of_file};

#[derive(Debug)]
struct Memory {
    len: u64,
    kind: u32,
    is_whole: bool,
    image: Option<ImageDescription>,
    own: Option<u64>,
    mapped: Option<usize>,
    shared: Option<Held<SharedMemory>>,
    order: Option<vk::Semaphore>,
    terms: Terms,
}

#[derive(Debug, Default)]
pub(crate) struct Memories {
    memories: Mutex<HashMap<vk::DeviceMemory, Memory>>,
    are_ordered: AtomicBool,
}

pub(crate) type Ordered = (Shared<SharedMemory>, vk::Semaphore);

impl Memories {
    pub(crate) fn ordered(&self, memory: vk::DeviceMemory) -> Option<Ordered> {
        let known = self.memories.lock();
        let known = known.get(&memory)?;
        Some((known.shared.as_ref()?.get()?, known.order?))
    }

    pub(crate) fn unattended(&self) -> Vec<Ordered> {
        let known = self.memories.lock();
        let ordered = known
            .values()
            .filter_map(|known| Some((known.shared.as_ref()?.get()?, known.order?)));
        ordered
            .filter(|(shared, _)| shared.turns().is_none())
            .collect()
    }

    pub(crate) fn are_ordered(&self) -> bool {
        self.are_ordered.load(Ordering::Acquire)
    }
}

fn imported(
    asked: &vk::ImportMemoryWin32HandleInfoKHR<'_>,
) -> Result<Shared<SharedMemory>, vk::Result> {
    let passed = unsafe {
        Passed::new(
            is_numbered(asked.handle_type),
            asked.handle as u64,
            asked.name,
        )
    };
    passed
        .find()
        .ok_or(vk::Result::ERROR_INVALID_EXTERNAL_HANDLE)
}

fn allocate_in(
    device: &Device,
    asked: &vk::MemoryAllocateInfo<'_>,
) -> Result<vk::DeviceMemory, vk::Result> {
    let mut asked = *asked;
    let mut chain = unsafe { Chain::copy(asked.p_next) };
    let given = chain.remove::<vk::ImportMemoryWin32HandleInfoKHR<'_>>();
    let shared = given.map(|given| imported(&given)).transpose()?;
    let mut terms = Terms::default();
    if let Some(export) = chain.remove::<vk::ExportMemoryWin32HandleInfoKHR<'_>>() {
        terms = unsafe { Terms::new(&raw const export.dw_access as *const u32, export.name) };
    }
    if let Some(export) = chain.find::<vk::ExportMemoryAllocateInfo<'_>>() {
        export.handle_types = of_file(export.handle_types);
    }
    let mut file = None;
    let mut order = None;
    if let Some(shared) = &shared {
        let backing = shared
            .backing()
            .ok_or(vk::Result::ERROR_INVALID_EXTERNAL_HANDLE)?;
        if !backing.is_whole {
            chain.remove::<vk::MemoryDedicatedAllocateInfo<'_>>();
        }
        if let Some(followed) = shared.order() {
            order = Some(device.follow(followed.timeline())?);
        }
        let brought = backing.file().map_err(|error| {
            tracing::warn!("failed to get shared memory: {error}");
            vk::Result::ERROR_INVALID_EXTERNAL_HANDLE
        })?;
        let brought = brought.into_raw_fd();
        asked.allocation_size = backing.len;
        asked.memory_type_index = backing.kind;
        chain.push(
            vk::ImportMemoryFdInfoKHR::default()
                .handle_type(vk::ExternalMemoryHandleTypeFlags::OPAQUE_FD)
                .fd(brought),
        );
        file = Some(brought);
    }
    let own = chain
        .find::<vk::ImportMemoryHostPointerInfoEXT<'_>>()
        .map(|given| given.p_host_pointer as u64);
    let alone = chain
        .find::<vk::MemoryDedicatedAllocateInfo<'_>>()
        .map(|given| given.image);
    let is_whole = alone.is_some();
    let image = alone
        .filter(|_| shared.is_none())
        .and_then(|image| device.images.lock().get(&image).copied());
    asked.p_next = chain.link();
    let memory = unsafe { device.raw.allocate_memory(&asked, None) }.inspect_err(|_| {
        drop(file.map(|file| unsafe { OwnedFd::from_raw_fd(file) }));
    })?;
    let known = Memory {
        len: asked.allocation_size,
        kind: asked.memory_type_index,
        is_whole,
        image,
        own,
        mapped: None,
        shared: shared.as_ref().map(Shared::hold),
        order,
        terms,
    };
    if order.is_some() {
        device.memories.are_ordered.store(true, Ordering::Release);
    }
    device.memories.memories.lock().insert(memory, known);
    Ok(memory)
}

pub(crate) unsafe extern "C" fn allocate(
    device: vk::Device,
    asked: *const vk::MemoryAllocateInfo<'_>,
    _allocator: *const c_void,
    memory: *mut vk::DeviceMemory,
) -> vk::Result {
    let Some(device) = known(device) else {
        return vk::Result::ERROR_DEVICE_LOST;
    };
    let made = allocate_in(&device, unsafe { &*asked });
    result(made.map(|made| unsafe { *memory = made }))
}

pub(crate) unsafe extern "C" fn free(
    device: vk::Device,
    memory: vk::DeviceMemory,
    _allocator: *const c_void,
) {
    let Some(device) = known(device) else {
        return;
    };
    take_back(&device, memory);
    let known = device.memories.memories.lock().remove(&memory);
    unsafe {
        device.raw.free_memory(memory, None);
        if let Some(order) = known.and_then(|known| known.order) {
            device.raw.destroy_semaphore(order, None);
        }
    }
}

fn place(
    device: &Device,
    placing: &Placing,
    memory: vk::DeviceMemory,
    offset: u64,
    len: u64,
) -> Result<u64, vk::Result> {
    const FAILED: vk::Result = vk::Result::ERROR_MEMORY_MAP_FAILED;
    let mut memories = device.memories.memories.lock();
    let known = memories.get_mut(&memory).ok_or(FAILED)?;
    if let Some(own) = known.own {
        return Ok(own + offset);
    }
    let start = offset - offset % placing.step;
    let end = if len == vk::WHOLE_SIZE {
        known.len
    } else {
        (offset + len).next_multiple_of(placing.step).min(known.len)
    };
    let range = reserve((end - start) as usize).map_err(|status| {
        tracing::warn!(%status, len = end - start, "no addresses for graphics memory");
        FAILED
    })?;
    let mut wanted =
        vk::MemoryMapPlacedInfoEXT::default().placed_address(range.start as *mut c_void);
    let asked = vk::MemoryMapInfoKHR::default()
        .flags(vk::MemoryMapFlags::PLACED_EXT)
        .memory(memory)
        .offset(start)
        .size(if end == known.len {
            vk::WHOLE_SIZE
        } else {
            end - start
        })
        .push_next(&mut wanted);
    let commands = &placing.commands;
    let mut mapped = std::ptr::null_mut();
    let done = unsafe {
        (commands.fp().map_memory2_khr)(commands.device(), &raw const asked, &raw mut mapped)
    };
    if done != vk::Result::SUCCESS {
        tracing::warn!("failed to map graphics memory: {done}");
        give_back(range.start);
        return Err(FAILED);
    }
    known.mapped = Some(range.start);
    Ok(range.start as u64 + (offset - start))
}

fn give_back(start: usize) {
    if let Err(status) = release(start) {
        tracing::warn!(%status, "failed to release addresses");
    }
}

fn take_back(device: &Device, memory: vk::DeviceMemory) {
    let mut memories = device.memories.memories.lock();
    let mapped = memories
        .get_mut(&memory)
        .and_then(|known| known.mapped.take());
    let (Some(start), Some(placing)) = (mapped, &device.placing) else {
        return;
    };
    let asked = vk::MemoryUnmapInfoKHR::default()
        .flags(vk::MemoryUnmapFlagsKHR::RESERVE_EXT)
        .memory(memory);
    let commands = &placing.commands;
    let done = unsafe { (commands.fp().unmap_memory2_khr)(commands.device(), &raw const asked) };
    if done != vk::Result::SUCCESS {
        tracing::warn!("failed to unmap graphics memory: {done}");
    }
    give_back(start);
}

fn map_in(
    device: vk::Device,
    memory: vk::DeviceMemory,
    offset: u64,
    len: u64,
) -> Result<u64, vk::Result> {
    let device: Arc<Device> = known(device).ok_or(vk::Result::ERROR_DEVICE_LOST)?;
    let Some(placing) = &device.placing else {
        tracing::error!("the driver cannot map memory where programs of 32 bits reach it");
        return Err(vk::Result::ERROR_MEMORY_MAP_FAILED);
    };
    place(&device, placing, memory, offset, len)
}

pub(crate) unsafe extern "C" fn map(
    device: vk::Device,
    memory: vk::DeviceMemory,
    offset: vk::DeviceSize,
    len: vk::DeviceSize,
    _flags: vk::MemoryMapFlags,
    to: *mut u64,
) -> vk::Result {
    let mapped = map_in(device, memory, offset, len);
    result(mapped.map(|address| unsafe { *to = address }))
}

pub(crate) unsafe extern "C" fn map_placed(
    device: vk::Device,
    asked: *const vk::MemoryMapInfoKHR<'_>,
    to: *mut u64,
) -> vk::Result {
    let asked = unsafe { &*asked };
    let mapped = map_in(device, asked.memory, asked.offset, asked.size);
    result(mapped.map(|address| unsafe { *to = address }))
}

pub(crate) unsafe extern "C" fn unmap(device: vk::Device, memory: vk::DeviceMemory) {
    if let Some(device) = known(device) {
        take_back(&device, memory);
    }
}

pub(crate) unsafe extern "C" fn unmap_placed(
    device: vk::Device,
    asked: *const vk::MemoryUnmapInfoKHR<'_>,
) -> vk::Result {
    unsafe { unmap(device, (*asked).memory) };
    vk::Result::SUCCESS
}

fn share(
    device: &Device,
    memory: vk::DeviceMemory,
    kind: vk::ExternalMemoryHandleTypeFlags,
) -> Result<Shared<SharedMemory>, vk::Result> {
    let mut memories = device.memories.memories.lock();
    let known = memories
        .get_mut(&memory)
        .ok_or(vk::Result::ERROR_OUT_OF_HOST_MEMORY)?;
    if let Some(shared) = known.shared.as_ref().and_then(Held::get) {
        return Ok(shared);
    }
    let request = vk::MemoryGetFdInfoKHR::default()
        .memory(memory)
        .handle_type(vk::ExternalMemoryHandleTypeFlags::OPAQUE_FD);
    let file = unsafe { device.files.memory.get_memory_fd(&request)? };
    let file = unsafe { OwnedFd::from_raw_fd(file) };
    let backing = Backing::new(file, known.len, known.kind, known.is_whole);
    let shared = match known.image {
        Some(image) if is_of_direct3d(kind) => {
            let (timeline, order) = device.lead()?;
            known.order = Some(timeline);
            device.memories.are_ordered.store(true, Ordering::Release);
            let has_handles = !is_numbered(kind);
            Shared::new(|| SharedMemory::of_image(backing, order, &image, has_handles))
        }
        _ => Shared::new(|| SharedMemory::new(backing)),
    };
    known.shared = Some(shared.hold());
    Ok(shared)
}

pub(crate) unsafe extern "C" fn handle(
    device: vk::Device,
    asked: *const vk::MemoryGetWin32HandleInfoKHR<'_>,
    to: *mut Handle,
) -> vk::Result {
    let asked = unsafe { &*asked };
    let done = || {
        let device = known(device).ok_or(vk::Result::ERROR_DEVICE_LOST)?;
        let shared = share(&device, asked.memory, asked.handle_type)?;
        let memories = device.memories.memories.lock();
        let terms = memories.get(&asked.memory).map(|known| &known.terms);
        let handle = terms
            .unwrap_or(&Terms::default())
            .hand_out(&shared, is_numbered(asked.handle_type))?;
        unsafe { *to = handle };
        Ok(())
    };
    result(done())
}

pub(crate) unsafe extern "C" fn handle_properties(
    device: vk::Device,
    kind: vk::ExternalMemoryHandleTypeFlags,
    handle: Handle,
    to: *mut vk::MemoryWin32HandlePropertiesKHR<'_>,
) -> vk::Result {
    let passed = unsafe { Passed::new(is_numbered(kind), handle.0, std::ptr::null()) };
    let shared = passed.find::<SharedMemory>();
    match (
        known(device),
        shared.as_ref().and_then(|shared| shared.backing()),
    ) {
        (Some(_), Some(backing)) => {
            unsafe { (*to).memory_type_bits = 1 << backing.kind };
            vk::Result::SUCCESS
        }
        _ => vk::Result::ERROR_INVALID_EXTERNAL_HANDLE,
    }
}
