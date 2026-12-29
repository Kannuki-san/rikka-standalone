use rikka_vulkan::{Device, Entry, Instance, vk};
use rikka_vulkan_memory::{Allocator, BlockSizes, Error, Owner, Placement, Request, Tiling};

const MIB: u64 = 1 << 20;
const SIZES: BlockSizes = BlockSizes {
    first: 4 * MIB,
    largest_device: 16 * MIB,
    largest_host: 8 * MIB,
};

struct Driver {
    instance: Instance,
    physical: vk::PhysicalDevice,
    device: Device,
}

impl Driver {
    fn new() -> Self {
        unsafe {
            let application = vk::ApplicationInfo::default().api_version(vk::API_VERSION_1_4);
            let info = vk::InstanceCreateInfo::default().application_info(&application);
            let instance = Entry::load().unwrap().create_instance(&info).unwrap();
            let physical = instance.enumerate_physical_devices().unwrap()[0];
            let queues = [vk::DeviceQueueCreateInfo::default().queue_priorities(&[1.0])];
            let mut features =
                vk::PhysicalDeviceVulkan12Features::default().buffer_device_address(true);
            let info = vk::DeviceCreateInfo::default()
                .queue_create_infos(&queues)
                .push_next(&mut features);
            let device = instance.create_device(physical, &info).unwrap();
            Self {
                instance,
                physical,
                device,
            }
        }
    }

    fn allocator(&self) -> Allocator {
        Allocator::new(&self.instance, self.physical, &self.device, SIZES)
    }

    fn buffer(&self, size: u64) -> (vk::Buffer, vk::MemoryRequirements) {
        let info = vk::BufferCreateInfo::default()
            .size(size)
            .usage(vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS);
        unsafe {
            let buffer = self.device.create_buffer(&info).unwrap();
            (buffer, self.device.get_buffer_memory_requirements(buffer))
        }
    }
}

impl Drop for Driver {
    fn drop(&mut self) {
        unsafe {
            self.device.destroy_device();
            self.instance.destroy_instance();
        }
    }
}

fn request(requirements: vk::MemoryRequirements, placement: Placement) -> Request<'static> {
    Request {
        name: "test",
        requirements,
        placement,
        tiling: Tiling::Linear,
        owner: None,
    }
}

#[test]
fn buffers_share_blocks_and_mapped_bytes_are_their_own() {
    let driver = Driver::new();
    let allocator = driver.allocator();
    let made: Vec<_> = (0..8u8)
        .map(|value| {
            let (buffer, requirements) = driver.buffer(100_000);
            let mut allocation = allocator
                .allocate(&request(requirements, Placement::Upload))
                .unwrap();
            let (memory, offset) = (allocation.memory(), allocation.offset());
            unsafe { driver.device.bind_buffer_memory(buffer, memory, offset) }.unwrap();
            allocation.bytes_mut().unwrap().fill(value);
            (buffer, allocation, value)
        })
        .collect();
    let usage = allocator.usage();
    assert_eq!((usage.blocks, usage.reserved), (1, SIZES.first));
    assert_eq!(usage.allocations.len(), 8);
    for (buffer, allocation, value) in made {
        assert!(
            allocation
                .bytes()
                .unwrap()
                .iter()
                .all(|byte| *byte == value)
        );
        unsafe { driver.device.destroy_buffer(buffer) };
        allocator.free(allocation);
    }
    assert_eq!((allocator.usage().taken, allocator.usage().blocks), (0, 1));
    allocator.trim();
    assert_eq!(allocator.usage().blocks, 0);
}

#[test]
fn blocks_double_and_what_is_larger_gets_its_own() {
    let driver = Driver::new();
    let allocator = driver.allocator();
    let (buffer, mut requirements) = driver.buffer(MIB);
    let mut allocate = |size| {
        requirements.size = size;
        let asked = request(requirements, Placement::Device);
        allocator.allocate(&asked).unwrap()
    };
    let shared: Vec<_> = (0..7).map(|_| allocate(3 * MIB)).collect();
    let own = allocate(64 * MIB);
    assert!(own.is_own() && shared.iter().all(|allocation| !allocation.is_own()));
    let reserved = allocator.usage().reserved;
    allocator.free(own);
    assert_eq!(reserved - allocator.usage().reserved, 64 * MIB);
    shared
        .into_iter()
        .for_each(|allocation| allocator.free(allocation));
    assert_eq!(allocator.usage().blocks, 1);
    unsafe { driver.device.destroy_buffer(buffer) };
}

#[test]
fn what_has_an_owner_shares_nothing() {
    let driver = Driver::new();
    let allocator = driver.allocator();
    let (buffer, requirements) = driver.buffer(4096);
    let allocation = allocator
        .allocate(&Request {
            owner: Some(Owner::Buffer(buffer)),
            ..request(requirements, Placement::Readback)
        })
        .unwrap();
    assert!(allocation.is_own());
    assert_eq!(
        (allocation.offset(), allocation.len()),
        (0, requirements.size)
    );
    unsafe { driver.device.destroy_buffer(buffer) };
    allocator.free(allocation);
    assert_eq!(allocator.usage().blocks, 0);
}

#[test]
fn a_purpose_no_memory_serves_is_refused() {
    let driver = Driver::new();
    let requirements = vk::MemoryRequirements {
        size: 64,
        alignment: 16,
        memory_type_bits: 0,
    };
    let refused = driver
        .allocator()
        .allocate(&request(requirements, Placement::Device));
    assert_eq!(refused.unwrap_err(), Error::Unsuitable);
}
