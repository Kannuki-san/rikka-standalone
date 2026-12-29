use std::sync::OnceLock;

use rikka_nt_kernel::subsystem::preferences;
use rikka_vulkan::vk;

use super::requirements;

#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    #[error("failed to load Vulkan: {0}")]
    Load(#[from] rikka_vulkan::LoadError),
    #[error("Vulkan failed: {0}")]
    Call(#[from] vk::Result),
    #[error("no graphics processor supports Vulkan 1.4 and all that is needed of it")]
    NoGpu,
    #[error("failed to allocate graphics memory: {0}")]
    Memory(#[from] rikka_vulkan_memory::Error),
    #[error("failed to share picture: {0}")]
    Share(#[from] std::io::Error),
    #[error("failed to translate shader: {0}")]
    Shader(#[from] rikka_nt_shader::Error),
    #[error("request is not readable: {0}")]
    Request(#[from] rikka_nt_abi::NtStatus),
}

pub(crate) struct Gpu {
    pub(crate) instance: rikka_vulkan::Instance,
    pub(crate) physical: vk::PhysicalDevice,
    pub(crate) properties: vk::PhysicalDeviceProperties,
    pub(crate) memory: vk::PhysicalDeviceMemoryProperties,
    pub(crate) bus: Bus,
    pub(crate) features: vk::PhysicalDeviceFeatures,
    has_24_bit_depth: bool,
    is_nvidia: bool,
    extensions: vk::ExtensionSet,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Bus {
    pub(crate) number: u32,
    pub(crate) device: u32,
    pub(crate) function: u32,
}

impl Gpu {
    pub(crate) fn current() -> Option<&'static Self> {
        static CURRENT: OnceLock<Option<Gpu>> = OnceLock::new();
        CURRENT
            .get_or_init(|| {
                Self::open()
                    .inspect_err(|error| tracing::error!("no graphics processor: {error}"))
                    .ok()
            })
            .as_ref()
    }

    fn open() -> Result<Self, Error> {
        let entry = unsafe { rikka_vulkan::Entry::load()? };
        let application = vk::ApplicationInfo::default()
            .engine_name(c"rikka-nt")
            .api_version(vk::API_VERSION_1_4);
        let information = vk::InstanceCreateInfo::default().application_info(&application);
        let instance = unsafe { entry.create_instance(&information)? };
        let physical = unsafe { instance.enumerate_physical_devices()? }
            .into_iter()
            .map(|device| {
                let properties = unsafe { instance.device_properties(device) };
                (device, properties)
            })
            .filter(|(device, properties)| is_fitting(&instance, *device, properties))
            .min_by_key(|(device, properties)| {
                let bus = bus_of(&instance, *device);
                let place = [bus.number, bus.device, bus.function].map(|part| part as u8);
                let kind = match properties.device_type {
                    vk::PhysicalDeviceType::DISCRETE_GPU => 0,
                    vk::PhysicalDeviceType::INTEGRATED_GPU => 1,
                    vk::PhysicalDeviceType::VIRTUAL_GPU => 2,
                    _ => 3,
                };
                (preferences().card != Some(place), kind)
            });
        let Some((physical, properties)) = physical else {
            unsafe { instance.destroy_instance() };
            return Err(Error::NoGpu);
        };
        Ok(Self {
            memory: unsafe { instance.device_memory(physical) },
            bus: bus_of(&instance, physical),
            is_nvidia: driver_of(&instance, physical) == vk::DriverId::NVIDIA_PROPRIETARY,
            features: unsafe { instance.device_features(physical) },
            has_24_bit_depth: has_24_bit_depth(&instance, physical),
            extensions: extensions_of(&instance, physical),
            instance,
            physical,
            properties,
        })
    }

    pub(super) fn has_24_bit_depth(&self) -> bool {
        self.has_24_bit_depth
    }

    pub(crate) fn most_anisotropy(&self) -> u32 {
        const MOST_OF_DIRECT3D: u32 = 16;
        if self.features.sampler_anisotropy == vk::TRUE {
            let most = self.properties.limits.max_sampler_anisotropy as u32;
            most.clamp(1, MOST_OF_DIRECT3D)
        } else {
            1
        }
    }

    pub(crate) fn links_shaders(&self) -> bool {
        self.is_nvidia
    }

    pub(crate) fn reads_constants_from_afar(&self) -> bool {
        self.is_nvidia
    }

    pub(crate) fn shader_binaries(&self) -> [u8; vk::UUID_SIZE as usize + size_of::<u32>()] {
        let mut told = vk::PhysicalDeviceShaderObjectPropertiesEXT::default();
        let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut told);
        unsafe {
            self.instance
                .get_physical_device_properties2(self.physical, &mut properties);
        }
        let mut name = [0; vk::UUID_SIZE as usize + size_of::<u32>()];
        let (identifier, version) = name.split_at_mut(vk::UUID_SIZE as usize);
        identifier.copy_from_slice(&told.shader_binary_uuid);
        version.copy_from_slice(&told.shader_binary_version.to_le_bytes());
        name
    }

    pub(crate) fn has_extension(&self, name: vk::Extension) -> bool {
        self.extensions.contains(name)
    }

    pub(crate) fn name(&self) -> String {
        self.properties.device_name().to_string_lossy().into_owned()
    }

    pub(crate) fn memory_use(&self, is_own: bool) -> (u64, u64) {
        let mut budget = vk::PhysicalDeviceMemoryBudgetPropertiesEXT::default();
        if self.has_extension(vk::Extension::ExtMemoryBudget) {
            let mut properties = vk::PhysicalDeviceMemoryProperties2::default();
            properties = properties.push_next(&mut budget);
            unsafe {
                self.instance
                    .get_physical_device_memory_properties2(self.physical, &mut properties);
            }
        }
        let heaps = &self.memory.memory_heaps();
        let is_meant = |heap: &vk::MemoryHeap| {
            heap.flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL) == is_own
        };
        let largest = (0..heaps.len())
            .filter(|index| is_meant(&heaps[*index]))
            .max_by_key(|index| heaps[*index].size);
        let Some(index) = largest else {
            return (0, 0);
        };
        match budget.heap_budget[index] {
            0 => (heaps[index].size, 0),
            budgeted => (budgeted, budget.heap_usage[index]),
        }
    }

    pub(crate) fn memory_sizes(&self) -> (u64, u64) {
        let heaps = &self.memory.memory_heaps();
        let sum = |is_local: bool| {
            heaps
                .iter()
                .filter(|heap| heap.flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL) == is_local)
                .map(|heap| heap.size)
                .max()
                .unwrap_or_default()
        };
        (sum(true), sum(false))
    }
}

fn extensions_of(
    instance: &rikka_vulkan::Instance,
    physical: vk::PhysicalDevice,
) -> vk::ExtensionSet {
    unsafe { instance.device_extensions(physical) }
        .inspect_err(|error| tracing::warn!("failed to list extensions: {error}"))
        .unwrap_or_default()
}

fn is_fitting(
    instance: &rikka_vulkan::Instance,
    physical: vk::PhysicalDevice,
    properties: &vk::PhysicalDeviceProperties,
) -> bool {
    let name = properties.device_name();
    if properties.api_version < vk::API_VERSION_1_4 {
        tracing::warn!(?name, "graphics processor is without Vulkan 1.4");
        return false;
    }
    let missing = requirements::missing(instance, physical, &extensions_of(instance, physical));
    if !missing.is_empty() {
        tracing::warn!(?name, ?missing, "graphics processor lacks what is needed");
    }
    missing.is_empty()
}

fn has_24_bit_depth(instance: &rikka_vulkan::Instance, physical: vk::PhysicalDevice) -> bool {
    let format = vk::Format::D24_UNORM_S8_UINT;
    let known = unsafe { instance.device_format(physical, format) };
    known
        .optimal_tiling_features
        .contains(vk::FormatFeatureFlags2::DEPTH_STENCIL_ATTACHMENT)
}

fn driver_of(instance: &rikka_vulkan::Instance, physical: vk::PhysicalDevice) -> vk::DriverId {
    let mut driver = vk::PhysicalDeviceDriverProperties::default();
    let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut driver);
    unsafe { instance.get_physical_device_properties2(physical, &mut properties) };
    driver.driver_id
}

fn bus_of(instance: &rikka_vulkan::Instance, physical: vk::PhysicalDevice) -> Bus {
    if !extensions_of(instance, physical).contains(vk::Extension::ExtPciBusInfo) {
        return Bus::default();
    }
    let mut bus = vk::PhysicalDevicePCIBusInfoPropertiesEXT::default();
    let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut bus);
    unsafe { instance.get_physical_device_properties2(physical, &mut properties) };
    Bus {
        number: bus.pci_bus,
        device: bus.pci_device,
        function: bus.pci_function,
    }
}
