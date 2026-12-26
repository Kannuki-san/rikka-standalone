use std::ffi::{CStr, CString, c_void};
use std::sync::OnceLock;

use ash::vk;

use super::{Device, Error, Gpu};

pub(super) const EXTENSIONS: [&CStr; 2] =
    [vk::NVX_BINARY_IMPORT_NAME, vk::NVX_IMAGE_VIEW_HANDLE_NAME];

pub(super) fn is_known(gpu: &Gpu) -> bool {
    EXTENSIONS.into_iter().all(|name| gpu.has_extension(name))
}

#[repr(C)]
struct TextureNumbers {
    kind: vk::StructureType,
    next: *const c_void,
    are_long: vk::Bool32,
}

type GetLongHandle =
    unsafe extern "system" fn(vk::Device, *const vk::ImageViewHandleInfoNVX<'_>) -> u64;

struct Functions {
    create_module: vk::PFN_vkCreateCuModuleNVX,
    destroy_module: vk::PFN_vkDestroyCuModuleNVX,
    create_function: vk::PFN_vkCreateCuFunctionNVX,
    destroy_function: vk::PFN_vkDestroyCuFunctionNVX,
    launch: vk::PFN_vkCmdCuLaunchKernelNVX,
    handle: vk::PFN_vkGetImageViewHandleNVX,
    long_handle: GetLongHandle,
    address: vk::PFN_vkGetImageViewAddressNVX,
}

pub(crate) struct Cuda {
    device: &'static Device,
    functions: Functions,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Start<'a> {
    pub(crate) function: vk::CuFunctionNVX,
    pub(crate) grid: [u32; 3],
    pub(crate) block: [u32; 3],
    pub(crate) shared_len: u32,
    pub(crate) arguments: &'a [u8],
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Known {
    Texture(vk::ImageView, vk::Sampler),
    Image(vk::ImageView),
    Surface(vk::ImageView),
}

impl Known {
    fn describe(self) -> vk::ImageViewHandleInfoNVX<'static> {
        let information = vk::ImageViewHandleInfoNVX::default();
        match self {
            Self::Texture(view, sampler) => information
                .image_view(view)
                .sampler(sampler)
                .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER),
            Self::Image(view) => information
                .image_view(view)
                .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE),
            Self::Surface(view) => information
                .image_view(view)
                .descriptor_type(vk::DescriptorType::STORAGE_IMAGE),
        }
    }
}

impl Functions {
    fn load(gpu: &Gpu, device: vk::Device) -> Option<Self> {
        let get = gpu.instance.fp_v1_0().get_device_proc_addr;
        let find = |name: &CStr| unsafe { get(device, name.as_ptr()) };
        macro_rules! function {
            ($name:literal as $kind:ty) => {
                unsafe { std::mem::transmute::<unsafe extern "system" fn(), $kind>(find($name)?) }
            };
        }
        Some(Self {
            create_module: function!(c"vkCreateCuModuleNVX" as vk::PFN_vkCreateCuModuleNVX),
            destroy_module: function!(c"vkDestroyCuModuleNVX" as vk::PFN_vkDestroyCuModuleNVX),
            create_function: function!(c"vkCreateCuFunctionNVX" as vk::PFN_vkCreateCuFunctionNVX),
            destroy_function: function!(
                c"vkDestroyCuFunctionNVX" as vk::PFN_vkDestroyCuFunctionNVX
            ),
            launch: function!(c"vkCmdCuLaunchKernelNVX" as vk::PFN_vkCmdCuLaunchKernelNVX),
            handle: function!(c"vkGetImageViewHandleNVX" as vk::PFN_vkGetImageViewHandleNVX),
            long_handle: function!(c"vkGetImageViewHandle64NVX" as GetLongHandle),
            address: function!(c"vkGetImageViewAddressNVX" as vk::PFN_vkGetImageViewAddressNVX),
        })
    }
}

impl Cuda {
    pub(crate) fn current() -> Option<&'static Self> {
        static CURRENT: OnceLock<Option<Cuda>> = OnceLock::new();
        let open = || {
            let device = Device::current()?;
            let functions = is_known(device.gpu)
                .then(|| Functions::load(device.gpu, device.raw.handle()))
                .flatten()?;
            Some(Self { device, functions })
        };
        CURRENT.get_or_init(open).as_ref()
    }

    fn raw(&self) -> vk::Device {
        self.device.raw.handle()
    }

    pub(crate) fn create_module(
        &self,
        code: &[u8],
        has_long_numbers: bool,
    ) -> Result<vk::CuModuleNVX, Error> {
        const TEXTURE_NUMBERS: i32 = 1_000_029_004;
        let numbers = TextureNumbers {
            kind: vk::StructureType::from_raw(TEXTURE_NUMBERS),
            next: std::ptr::null(),
            are_long: vk::TRUE,
        };
        let mut information = vk::CuModuleCreateInfoNVX::default().data(code);
        if has_long_numbers {
            information.p_next = (&raw const numbers).cast();
        }
        let mut module = vk::CuModuleNVX::null();
        let create = self.functions.create_module;
        unsafe { create(self.raw(), &information, std::ptr::null(), &mut module) }.result()?;
        Ok(module)
    }

    pub(crate) fn destroy_module(&self, module: vk::CuModuleNVX) {
        unsafe { (self.functions.destroy_module)(self.raw(), module, std::ptr::null()) };
    }

    pub(crate) fn create_function(
        &self,
        module: vk::CuModuleNVX,
        name: &CStr,
    ) -> Result<vk::CuFunctionNVX, Error> {
        let information = vk::CuFunctionCreateInfoNVX::default()
            .module(module)
            .name(name);
        let mut function = vk::CuFunctionNVX::null();
        let create = self.functions.create_function;
        unsafe { create(self.raw(), &information, std::ptr::null(), &mut function) }.result()?;
        Ok(function)
    }

    pub(crate) fn destroy_function(&self, function: vk::CuFunctionNVX) {
        unsafe { (self.functions.destroy_function)(self.raw(), function, std::ptr::null()) };
    }

    pub(crate) fn start(&self, commands: vk::CommandBuffer, start: &Start<'_>) {
        const ARGUMENTS: usize = 1;
        const ARGUMENTS_LEN: usize = 2;
        const END: usize = 0;
        let len = start.arguments.len();
        let extras: [*const c_void; 5] = [
            ARGUMENTS as *const c_void,
            start.arguments.as_ptr().cast(),
            ARGUMENTS_LEN as *const c_void,
            (&raw const len).cast(),
            END as *const c_void,
        ];
        let [grid_dim_x, grid_dim_y, grid_dim_z] = start.grid;
        let [block_dim_x, block_dim_y, block_dim_z] = start.block;
        let information = vk::CuLaunchInfoNVX {
            function: start.function,
            grid_dim_x,
            grid_dim_y,
            grid_dim_z,
            block_dim_x,
            block_dim_y,
            block_dim_z,
            shared_mem_bytes: start.shared_len,
            extra_count: 1,
            p_extras: extras.as_ptr(),
            ..Default::default()
        };
        unsafe { (self.functions.launch)(commands, &information) };
    }

    pub(crate) fn number(&self, known: Known) -> u32 {
        unsafe { (self.functions.handle)(self.raw(), &known.describe()) }
    }

    pub(crate) fn long_number(&self, known: Known) -> u64 {
        unsafe { (self.functions.long_handle)(self.raw(), &known.describe()) }
    }

    pub(crate) fn place(&self, view: vk::ImageView) -> Result<(u64, u64), Error> {
        let mut place = vk::ImageViewAddressPropertiesNVX::default();
        unsafe { (self.functions.address)(self.raw(), view, &mut place) }.result()?;
        Ok((place.device_address, place.size))
    }

    pub(crate) fn sampler_behind(&self, descriptor: &[u8]) -> Option<vk::Sampler> {
        let samplers = self.device.samplers.lock();
        let is_it = |sampler: &&vk::Sampler| {
            let known = self.device.descriptors.sampler(sampler);
            known.bytes() == descriptor
        };
        samplers.values().find(is_it).copied()
    }

    pub(crate) fn version(&self) -> [u32; 2] {
        let gpu = self.device.gpu;
        let mut version = vk::PhysicalDeviceCudaKernelLaunchPropertiesNV::default();
        if gpu.has_extension(ash::nv::cuda_kernel_launch::NAME) {
            let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut version);
            unsafe {
                gpu.instance
                    .get_physical_device_properties2(gpu.physical, &mut properties);
            }
        }
        [
            version.compute_capability_major,
            version.compute_capability_minor,
        ]
    }
}

pub(crate) fn first_kernel(code: &[u8]) -> Option<CString> {
    const MAGIC: &[u8] = b"\x7fELF";
    const PREFIX: &[u8] = b".text.";
    const TABLE_AT: usize = 0x28;
    const ENTRY_LEN: usize = 0x40;
    const COUNT_AT: usize = 0x3c;
    const NAMES_AT: usize = 0x3e;
    const PLACE_AT: usize = 0x18;
    let short = |at: usize| -> Option<usize> {
        let bytes = code.get(at..)?.first_chunk()?;
        Some(u16::from_le_bytes(*bytes).into())
    };
    let half = |at: usize| -> Option<usize> {
        let bytes = code.get(at..)?.first_chunk()?;
        Some(u32::from_le_bytes(*bytes) as usize)
    };
    let word = |at: usize| -> Option<usize> {
        let bytes = code.get(at..)?.first_chunk()?;
        usize::try_from(u64::from_le_bytes(*bytes)).ok()
    };
    if !code.starts_with(MAGIC) {
        return None;
    }
    let table = word(TABLE_AT)?;
    let section = |index: usize| table.checked_add(index * ENTRY_LEN);
    let names = word(section(short(NAMES_AT)?)?.checked_add(PLACE_AT)?)?;
    (0..short(COUNT_AT)?).find_map(|index| {
        let name = code.get(names.checked_add(half(section(index)?)?)?..)?;
        let name = CStr::from_bytes_until_nul(name).ok()?.to_bytes();
        CString::new(name.strip_prefix(PREFIX)?).ok()
    })
}
