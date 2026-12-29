use std::collections::HashMap;
use std::time::{Duration, Instant};

use rikka_sync::Mutex;
use rikka_vulkan::{Device, Instance, vk};
use rikka_vulkan_memory as store;
use store::{Allocator, BlockSizes, Owner, Request, Tiling};

use crate::error::Result;

pub use rikka_vulkan_memory::Allocation;

pub const MEMORY_TARGET: &str = "rikka_renderer::memory";

pub(crate) const MB: u64 = 1024 * 1024;

const ATTACHMENT_PRIORITY: f32 = 1.0;

const LARGE_TARGET: u64 = MB;

const BUDGET_EVERY: Duration = Duration::from_secs(5);

const PRESSURE_THRESHOLD: f64 = 0.9;

const BLOCK_SIZES: BlockSizes = BlockSizes {
    first: 4 * MB,
    largest_device: 32 * MB,
    largest_host: 16 * MB,
};

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct MemoryFeatures {
    pub budget: bool,
    pub pageable: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct HeapBudget {
    pub heap: u32,
    pub device_local: bool,
    pub usage: u64,
    pub budget: u64,
}

impl HeapBudget {
    fn under_pressure(&self) -> bool {
        self.budget > 0 && self.usage as f64 >= self.budget as f64 * PRESSURE_THRESHOLD
    }
}

#[derive(Default)]
struct Kind {
    bytes: u64,
    count: u32,
    largest: u64,
}

#[derive(Default)]
struct BudgetWatch {
    checked: Option<Instant>,
    under_pressure: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    Device,
    Upload,
    Readback,
    Staging,
}

impl Placement {
    fn within(self) -> store::Placement {
        match self {
            Self::Device => store::Placement::Device,
            Self::Upload | Self::Staging => store::Placement::Upload,
            Self::Readback => store::Placement::Readback,
        }
    }
}

/// A buffer with the memory it lies in.
pub(crate) struct BoundBuffer {
    pub handle: vk::Buffer,
    pub allocation: Allocation,
    pub address: vk::DeviceAddress,
}

pub(crate) struct DeviceMemory {
    instance: Instance,
    physical: vk::PhysicalDevice,
    device: Device,
    allocator: Allocator,
    features: MemoryFeatures,
    host_types: u32,
    staging_types: u32,
    lazy_types: u32,
    watch: Mutex<BudgetWatch>,
}

impl DeviceMemory {
    pub(crate) fn new(
        instance: &Instance,
        physical: vk::PhysicalDevice,
        device: &Device,
        features: MemoryFeatures,
    ) -> Self {
        use vk::MemoryPropertyFlags as Properties;
        let types = unsafe { instance.device_memory(physical) };
        Self {
            instance: instance.clone(),
            physical,
            device: device.clone(),
            allocator: Allocator::new(instance, physical, device, BLOCK_SIZES),
            features,
            host_types: memory_types_with(&types, Properties::empty(), Properties::DEVICE_LOCAL),
            staging_types: memory_types_with(
                &types,
                Properties::HOST_VISIBLE | Properties::HOST_COHERENT,
                Properties::DEVICE_LOCAL,
            ),
            lazy_types: memory_types_with(
                &types,
                Properties::LAZILY_ALLOCATED,
                Properties::empty(),
            ),
            watch: Mutex::new(BudgetWatch::default()),
        }
    }

    pub(crate) fn allocate_image(
        &self,
        name: &str,
        image: vk::Image,
        usage: vk::ImageUsageFlags,
    ) -> Result<Allocation> {
        let info = vk::ImageMemoryRequirementsInfo2::default().image(image);
        let mut dedicated = vk::MemoryDedicatedRequirements::default();
        let mut requirements = vk::MemoryRequirements2::default().push_next(&mut dedicated);
        unsafe {
            self.device
                .get_image_memory_requirements2(&info, &mut requirements)
        };
        let requirements = requirements.memory_requirements;
        let is_attachment = usage.intersects(
            vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT,
        );
        let is_large = is_attachment && requirements.size >= LARGE_TARGET;
        let request = Request {
            name,
            requirements,
            placement: store::Placement::Device,
            tiling: Tiling::Optimal,
            owner: (is_large || prefers_own(&dedicated)).then_some(Owner::Image(image)),
        };
        if usage.contains(vk::ImageUsageFlags::TRANSIENT_ATTACHMENT)
            && let Some(allocation) = self.allocate_lazily(&request, image)
        {
            return Ok(allocation);
        }
        let allocation = self.allocate(request)?;
        if is_attachment {
            self.raise_priority(&allocation);
        }
        Ok(allocation)
    }

    pub(crate) fn allocate_heap(
        &self,
        name: &str,
        requirements: vk::MemoryRequirements,
    ) -> Result<Allocation> {
        self.allocate(Request {
            name,
            requirements,
            placement: store::Placement::Device,
            tiling: Tiling::Optimal,
            owner: None,
        })
    }

    fn allocate_lazily(&self, request: &Request<'_>, image: vk::Image) -> Option<Allocation> {
        let mut requirements = request.requirements;
        requirements.memory_type_bits &= self.lazy_types;
        if requirements.memory_type_bits == 0 {
            return None;
        }
        let request = Request {
            requirements,
            owner: Some(Owner::Image(image)),
            ..*request
        };
        let allocated = self.allocator.allocate(&request);
        allocated
            .inspect_err(|error| {
                tracing::debug!(
                    name = request.name,
                    "lazily allocated memory unavailable: {error}"
                )
            })
            .ok()
    }

    /// Makes a buffer, which must be for use by its address, in memory of its
    /// own or a part of a block.
    pub(crate) fn create_buffer(
        &self,
        name: &str,
        info: &vk::BufferCreateInfo<'_>,
        placement: Placement,
    ) -> Result<BoundBuffer> {
        let handle = unsafe { self.device.create_buffer(info)? };
        let allocation = self
            .allocate_buffer(name, handle, placement)
            .inspect_err(|_| unsafe { self.device.destroy_buffer(handle) })?;
        let at = vk::BufferDeviceAddressInfo::default().buffer(handle);
        let (memory, offset) = (allocation.memory(), allocation.offset());
        let bound = unsafe {
            self.device
                .bind_buffer_memory(handle, memory, offset)
                .map(|()| self.device.get_buffer_device_address(&at))
        };
        match bound {
            Ok(address) => Ok(BoundBuffer {
                handle,
                allocation,
                address,
            }),
            Err(error) => {
                unsafe { self.device.destroy_buffer(handle) };
                self.free(allocation);
                Err(error.into())
            }
        }
    }

    pub(crate) unsafe fn destroy_buffer(&self, buffer: BoundBuffer) {
        unsafe { self.device.destroy_buffer(buffer.handle) };
        self.free(buffer.allocation);
    }

    fn allocate_buffer(
        &self,
        name: &str,
        buffer: vk::Buffer,
        placement: Placement,
    ) -> Result<Allocation> {
        let info = vk::BufferMemoryRequirementsInfo2::default().buffer(buffer);
        let mut dedicated = vk::MemoryDedicatedRequirements::default();
        let mut requirements = vk::MemoryRequirements2::default().push_next(&mut dedicated);
        unsafe {
            self.device
                .get_buffer_memory_requirements2(&info, &mut requirements)
        };
        let mut requirements = requirements.memory_requirements;
        let is_staging = placement == Placement::Staging;
        if is_staging && requirements.memory_type_bits & self.staging_types != 0 {
            requirements.memory_type_bits &= self.staging_types;
        }
        self.allocate(Request {
            name,
            requirements,
            placement: placement.within(),
            tiling: Tiling::Linear,
            owner: (is_staging || prefers_own(&dedicated)).then_some(Owner::Buffer(buffer)),
        })
    }

    fn allocate(&self, request: Request<'_>) -> Result<Allocation> {
        self.check_budget();
        let refused = match self.allocator.allocate(&request) {
            Ok(allocation) => return Ok(allocation),
            Err(refused) => refused,
        };
        if refused != store::Error::Full || request.placement != store::Placement::Device {
            return Err(refused.into());
        }
        self.report_exhaustion(request.name);
        let mut requirements = request.requirements;
        requirements.memory_type_bits &= self.host_types;
        if requirements.memory_type_bits == 0 {
            return Err(refused.into());
        }
        tracing::warn!(
            name = request.name,
            "video memory exhausted, falling back to system memory"
        );
        Ok(self.allocator.allocate(&Request {
            requirements,
            placement: store::Placement::Anywhere,
            ..request
        })?)
    }

    fn raise_priority(&self, allocation: &Allocation) {
        if self.features.pageable && allocation.is_own() {
            unsafe {
                self.device
                    .set_device_memory_priority(allocation.memory(), ATTACHMENT_PRIORITY)
            };
        }
    }

    pub(crate) fn free(&self, allocation: Allocation) {
        self.allocator.free(allocation);
    }

    /// Gives blocks nothing lies in back to the driver.
    pub(crate) fn trim(&self) {
        self.allocator.trim();
    }

    pub(crate) fn budget(&self) -> Option<Vec<HeapBudget>> {
        if !self.features.budget {
            return None;
        }
        let mut budget = vk::PhysicalDeviceMemoryBudgetPropertiesEXT::default();
        let mut properties = vk::PhysicalDeviceMemoryProperties2::default().push_next(&mut budget);
        unsafe {
            self.instance
                .get_physical_device_memory_properties2(self.physical, &mut properties)
        };
        let memory = properties.memory_properties;
        Some(
            memory
                .memory_heaps()
                .iter()
                .enumerate()
                .map(|(index, heap)| HeapBudget {
                    heap: index as u32,
                    device_local: heap.flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL),
                    usage: budget.heap_usage[index],
                    budget: budget.heap_budget[index],
                })
                .collect(),
        )
    }

    fn check_budget(&self) {
        let now = Instant::now();
        let mut watch = self.watch.lock();
        if watch
            .checked
            .is_some_and(|checked| now.duration_since(checked) < BUDGET_EVERY)
        {
            return;
        }
        watch.checked = Some(now);
        self.report_usage();
        let Some(heaps) = self.budget() else { return };
        let under_pressure: Vec<&HeapBudget> = heaps
            .iter()
            .filter(|heap| heap.device_local && heap.under_pressure())
            .collect();
        match (under_pressure.is_empty(), watch.under_pressure) {
            (false, false) => {
                for heap in under_pressure {
                    tracing::warn!(
                        heap = heap.heap,
                        used_mb = heap.usage / MB,
                        budget_mb = heap.budget / MB,
                        "video memory is nearly exhausted"
                    );
                }
                watch.under_pressure = true;
            }
            (true, true) => watch.under_pressure = false,
            _ => {}
        }
    }

    fn report_exhaustion(&self, name: &str) {
        match self.budget() {
            Some(heaps) => {
                for heap in heaps.iter().filter(|heap| heap.device_local) {
                    tracing::warn!(
                        name,
                        heap = heap.heap,
                        used_mb = heap.usage / MB,
                        budget_mb = heap.budget / MB,
                        "video memory allocation failed"
                    );
                }
            }
            None => tracing::warn!(name, "video memory allocation failed"),
        }
    }

    pub(crate) fn report_usage(&self) {
        if !tracing::enabled!(target: MEMORY_TARGET, tracing::Level::DEBUG) {
            return;
        }
        let usage = self.allocator.usage();
        let mut by_name: HashMap<String, Kind> = HashMap::new();
        for (name, bytes) in &usage.allocations {
            let kind: String = name.chars().filter(|c| !c.is_ascii_digit()).collect();
            let entry = by_name.entry(kind).or_default();
            entry.bytes += bytes;
            entry.count += 1;
            entry.largest = entry.largest.max(*bytes);
        }
        let mut kinds: Vec<(String, Kind)> = by_name.into_iter().collect();
        kinds.sort_by_key(|(_, kind)| std::cmp::Reverse(kind.bytes));
        tracing::debug!(
            target: MEMORY_TARGET,
            allocated_kb = usage.taken / 1024,
            reserved_kb = usage.reserved / 1024,
            blocks = usage.blocks,
            "gpu memory"
        );
        for (kind, usage) in kinds.into_iter().take(24) {
            tracing::debug!(
                target: MEMORY_TARGET,
                kind,
                kb = usage.bytes / 1024,
                count = usage.count,
                largest_kb = usage.largest / 1024,
                "gpu memory kind"
            );
        }
    }
}

fn prefers_own(dedicated: &vk::MemoryDedicatedRequirements<'_>) -> bool {
    dedicated.prefers_dedicated_allocation.get() || dedicated.requires_dedicated_allocation.get()
}

fn memory_types_with(
    properties: &vk::PhysicalDeviceMemoryProperties,
    with: vk::MemoryPropertyFlags,
    without: vk::MemoryPropertyFlags,
) -> u32 {
    properties
        .memory_types()
        .iter()
        .enumerate()
        .filter(|(_, memory)| {
            memory.property_flags.contains(with) && !memory.property_flags.intersects(without)
        })
        .fold(0u32, |bits, (index, _)| bits | (1 << index))
}
