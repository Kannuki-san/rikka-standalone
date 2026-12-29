use std::ptr::NonNull;

use rikka_sync::Mutex;
use rikka_vulkan::{Device, Instance, vk};
use vk::MemoryPropertyFlags as Properties;

use crate::ranges::{Range, Ranges};
use crate::{Error, Result};

/// Who reaches memory, and how.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    /// Only the device.
    Device,
    /// The processor writes and the device reads.
    Upload,
    /// The device writes and the processor reads.
    Readback,
    /// Whatever the requirements leave over.
    Anywhere,
}

impl Placement {
    /// What memory should have, from what is best to what must be.
    const fn wishes(self) -> [Properties; 2] {
        const SEEN: Properties = Properties::HOST_VISIBLE.union(Properties::HOST_COHERENT);
        match self {
            Self::Device => [Properties::DEVICE_LOCAL; 2],
            Self::Upload => [SEEN.union(Properties::DEVICE_LOCAL), SEEN],
            Self::Readback => [SEEN.union(Properties::HOST_CACHED), SEEN],
            Self::Anywhere => [Properties::empty(); 2],
        }
    }
}

/// Whether bytes lie one behind the other, as in every buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tiling {
    Linear,
    Optimal,
}

/// What memory of its own is for.
#[derive(Clone, Copy, Debug)]
pub enum Owner {
    Buffer(vk::Buffer),
    Image(vk::Image),
}

#[derive(Clone, Copy, Debug)]
pub struct Request<'a> {
    pub name: &'a str,
    pub requirements: vk::MemoryRequirements,
    pub placement: Placement,
    pub tiling: Tiling,
    /// Whom the memory shall belong to alone.
    pub owner: Option<Owner>,
}

/// How large blocks are: the first of a kind and, doubling, the largest.
#[derive(Clone, Copy, Debug)]
pub struct BlockSizes {
    pub first: u64,
    pub largest_device: u64,
    pub largest_host: u64,
}

/// A piece of device memory, to be given back to its [`Allocator`].
#[derive(Debug)]
pub struct Allocation {
    memory: vk::DeviceMemory,
    kind: u32,
    range: Range,
    mapped: Option<NonNull<u8>>,
    is_own: bool,
}

unsafe impl Send for Allocation {}
unsafe impl Sync for Allocation {}

impl Allocation {
    #[must_use]
    pub const fn memory(&self) -> vk::DeviceMemory {
        self.memory
    }

    #[must_use]
    pub const fn offset(&self) -> u64 {
        self.range.offset
    }

    #[must_use]
    pub const fn len(&self) -> u64 {
        self.range.len
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.range.len == 0
    }

    /// Whether nothing else lies in the memory.
    #[must_use]
    pub const fn is_own(&self) -> bool {
        self.is_own
    }

    #[must_use]
    pub const fn mapped(&self) -> Option<NonNull<u8>> {
        self.mapped
    }

    #[must_use]
    pub fn bytes(&self) -> Option<&[u8]> {
        let len = self.len() as usize;
        self.mapped
            .map(|start| unsafe { std::slice::from_raw_parts(start.as_ptr(), len) })
    }

    pub fn bytes_mut(&mut self) -> Option<&mut [u8]> {
        let len = self.len() as usize;
        self.mapped
            .map(|start| unsafe { std::slice::from_raw_parts_mut(start.as_ptr(), len) })
    }
}

/// How much of the memory of the driver is in use, and by what.
#[derive(Clone, Debug, Default)]
pub struct Usage {
    pub taken: u64,
    pub reserved: u64,
    pub blocks: usize,
    pub allocations: Vec<(Box<str>, u64)>,
}

#[derive(Debug)]
struct Block {
    memory: vk::DeviceMemory,
    mapped: Option<NonNull<u8>>,
    ranges: Ranges,
    named: Vec<Option<Named>>,
}

unsafe impl Send for Block {}

#[derive(Debug)]
struct Named {
    name: Box<str>,
    len: u64,
}

impl Block {
    fn divide(&mut self, kind: usize, name: &str, len: u64, alignment: u64) -> Option<Allocation> {
        let range = self.ranges.take(len, alignment)?;
        let slot = range.slot as usize;
        if slot >= self.named.len() {
            self.named.resize_with(slot + 1, || None);
        }
        self.named[slot] = Some(Named {
            name: name.into(),
            len: range.len,
        });
        Some(Allocation {
            memory: self.memory,
            kind: kind as u32,
            mapped: self
                .mapped
                .map(|start| unsafe { start.add(range.offset as usize) }),
            range,
            is_own: false,
        })
    }

    fn join(&mut self, range: Range) {
        self.named[range.slot as usize] = None;
        self.ranges.give_back(range);
    }

    fn named(&self) -> impl Iterator<Item = &Named> {
        self.named.iter().flatten()
    }
}

#[derive(Debug)]
struct Kind {
    properties: Properties,
    blocks: Mutex<Vec<Block>>,
    alone: Mutex<Vec<Block>>,
}

/// Takes memory from a device and divides it.
///
/// Threads may share it: while one waits for the driver to make or free memory
/// that belongs to one resource alone, the others go on.
#[derive(Debug)]
pub struct Allocator {
    device: Device,
    granularity: u64,
    sizes: BlockSizes,
    kinds: Vec<Kind>,
}

impl Allocator {
    /// An allocator for a device whose buffers may have addresses.
    #[must_use]
    pub fn new(
        instance: &Instance,
        physical: vk::PhysicalDevice,
        device: &Device,
        sizes: BlockSizes,
    ) -> Self {
        let (memory, properties) = unsafe {
            (
                instance.device_memory(physical),
                instance.device_properties(physical),
            )
        };
        let kinds = memory.memory_types().iter().map(|kind| Kind {
            properties: kind.property_flags,
            blocks: Mutex::default(),
            alone: Mutex::default(),
        });
        Self {
            device: device.clone(),
            granularity: properties.limits.buffer_image_granularity,
            sizes,
            kinds: kinds.collect(),
        }
    }

    pub fn allocate(&self, request: &Request<'_>) -> Result<Allocation> {
        let mut failure = Error::Unsuitable;
        let mut asked = 0;
        for wish in request.placement.wishes() {
            let fitting = self.kinds.iter().enumerate().position(|(at, kind)| {
                let bits = request.requirements.memory_type_bits & !asked;
                bits & (1 << at) != 0 && kind.properties.contains(wish)
            });
            let Some(kind) = fitting else {
                continue;
            };
            asked |= 1 << kind;
            match self.allocate_from(kind, request) {
                Err(error) => failure = error,
                allocated => return allocated,
            }
        }
        Err(failure)
    }

    fn allocate_from(&self, at: usize, request: &Request<'_>) -> Result<Allocation> {
        let mut len = request.requirements.size;
        let mut alignment = request.requirements.alignment;
        if request.owner.is_some() {
            return self.allocate_alone(at, len, request);
        }
        if request.tiling == Tiling::Optimal {
            len = len.next_multiple_of(self.granularity);
            alignment = alignment.max(self.granularity);
        }
        let mut blocks = self.kinds[at].blocks.lock();
        let found = blocks
            .iter_mut()
            .find_map(|block| block.divide(at, request.name, len, alignment));
        if let Some(allocation) = found {
            return Ok(allocation);
        }
        let wanted = self.next_size(at, blocks.len());
        if len <= wanted {
            match self.reserve(at, wanted, None) {
                Ok(mut block) => {
                    let allocation = block
                        .divide(at, request.name, len, alignment)
                        .expect("a new block has room");
                    blocks.push(block);
                    return Ok(allocation);
                }
                Err(Error::Full) => {}
                Err(error) => return Err(error),
            }
        }
        drop(blocks);
        self.allocate_alone(at, len, request)
    }

    fn allocate_alone(&self, at: usize, len: u64, request: &Request<'_>) -> Result<Allocation> {
        let mut block = self.reserve(at, len, request.owner)?;
        let allocation = block
            .divide(at, request.name, len, 1)
            .expect("a block has room for what it was made for");
        self.kinds[at].alone.lock().push(block);
        Ok(Allocation {
            is_own: true,
            ..allocation
        })
    }

    fn next_size(&self, at: usize, blocks: usize) -> u64 {
        let largest = match self.is_seen(at) {
            true => self.sizes.largest_host,
            false => self.sizes.largest_device,
        };
        let doubled = self.sizes.first << blocks.min(16);
        doubled.min(largest)
    }

    fn is_seen(&self, at: usize) -> bool {
        self.kinds[at].properties.contains(Properties::HOST_VISIBLE)
    }

    fn reserve(&self, at: usize, len: u64, owner: Option<Owner>) -> Result<Block> {
        let mut flags =
            vk::MemoryAllocateFlagsInfo::default().flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);
        let mut dedicated = match owner {
            Some(Owner::Buffer(buffer)) => {
                vk::MemoryDedicatedAllocateInfo::default().buffer(buffer)
            }
            Some(Owner::Image(image)) => vk::MemoryDedicatedAllocateInfo::default().image(image),
            None => vk::MemoryDedicatedAllocateInfo::default(),
        };
        let mut info = vk::MemoryAllocateInfo::default()
            .allocation_size(len)
            .memory_type_index(at as u32);
        if !matches!(owner, Some(Owner::Image(_))) {
            info = info.push_next(&mut flags);
        }
        if owner.is_some() {
            info = info.push_next(&mut dedicated);
        }
        let memory = unsafe { self.device.allocate_memory(&info)? };
        let mapped = match self.is_seen(at) {
            true => self.map(memory).inspect_err(|_| self.give_back(memory))?,
            false => None,
        };
        Ok(Block {
            memory,
            mapped,
            ranges: Ranges::new(len),
            named: Vec::new(),
        })
    }

    fn map(&self, memory: vk::DeviceMemory) -> Result<Option<NonNull<u8>>> {
        let info = vk::MemoryMapInfo::default()
            .memory(memory)
            .size(vk::WHOLE_SIZE);
        let address = unsafe { self.device.map_memory2(&info)? };
        Ok(NonNull::new(address.cast()))
    }

    fn give_back(&self, memory: vk::DeviceMemory) {
        unsafe { self.device.free_memory(memory) };
    }

    /// Takes an allocation back once nothing uses it any more. One empty block
    /// of each kind of memory stays for what comes next.
    pub fn free(&self, allocation: Allocation) {
        let kind = &self.kinds[allocation.kind as usize];
        let holders = match allocation.is_own {
            true => &kind.alone,
            false => &kind.blocks,
        };
        let mut blocks = holders.lock();
        let at = blocks
            .iter()
            .position(|block| block.memory == allocation.memory)
            .expect("an allocation is freed where it was made");
        blocks[at].join(allocation.range);
        if !blocks[at].ranges.is_empty() {
            return;
        }
        let empty = blocks.iter().filter(|block| block.ranges.is_empty());
        if !allocation.is_own && empty.count() == 1 {
            return;
        }
        let block = blocks.swap_remove(at);
        drop(blocks);
        self.give_back(block.memory);
    }

    /// Gives the driver back every block nothing lies in.
    pub fn trim(&self) {
        for kind in &self.kinds {
            let empty: Vec<_> = kind
                .blocks
                .lock()
                .extract_if(.., |block| block.ranges.is_empty())
                .collect();
            for block in empty {
                self.give_back(block.memory);
            }
        }
    }

    #[must_use]
    pub fn usage(&self) -> Usage {
        let mut usage = Usage::default();
        for holders in self.holders() {
            for block in holders.lock().iter() {
                usage.taken += block.ranges.taken();
                usage.reserved += block.ranges.len();
                usage.blocks += 1;
                let named = block.named();
                let named = named.map(|named| (named.name.clone(), named.len));
                usage.allocations.extend(named);
            }
        }
        usage
    }

    fn holders(&self) -> impl Iterator<Item = &Mutex<Vec<Block>>> {
        let kinds = self.kinds.iter();
        kinds.flat_map(|kind| [&kind.blocks, &kind.alone])
    }
}

impl Drop for Allocator {
    fn drop(&mut self) {
        for holders in self.holders() {
            for block in holders.lock().iter() {
                for Named { name, .. } in block.named() {
                    tracing::warn!(%name, "device memory outlives its device");
                }
                self.give_back(block.memory);
            }
        }
    }
}
