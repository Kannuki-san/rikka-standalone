use ash::{ext, vk};
use rikka_nt_shader::Slot;

use super::{Device, Error, Gpu};

const LARGEST: usize = 64;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Descriptor {
    bytes: [u8; LARGEST],
    len: usize,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ShortDescriptor {
    bytes: [u8; Self::LONGEST],
    len: u8,
}

#[inline]
pub(crate) unsafe fn put_descriptor(bytes: &[u8], to: *mut u8) {
    unsafe fn copy<const LEN: usize>(from: *const u8, to: *mut u8) {
        unsafe {
            to.cast::<[u8; LEN]>()
                .write(from.cast::<[u8; LEN]>().read())
        };
    }
    let from = bytes.as_ptr();
    unsafe {
        match bytes.len() {
            8 => copy::<8>(from, to),
            16 => copy::<16>(from, to),
            32 => copy::<32>(from, to),
            64 => copy::<64>(from, to),
            len => to.copy_from_nonoverlapping(from, len),
        }
    }
}

impl ShortDescriptor {
    const LONGEST: usize = 16;

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.bytes[..self.len.into()]
    }
}

impl Descriptor {
    pub(crate) const LONGEST: usize = LARGEST;

    pub(super) fn written(len: usize, write: impl FnOnce(&mut [u8])) -> Self {
        let mut bytes = [0; LARGEST];
        write(&mut bytes[..len]);
        Self { bytes, len }
    }

    pub(crate) fn short(&self) -> Option<ShortDescriptor> {
        let mut bytes = [0; ShortDescriptor::LONGEST];
        bytes.get_mut(..self.len)?.copy_from_slice(self.bytes());
        Some(ShortDescriptor {
            bytes,
            len: self.len as u8,
        })
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

pub(crate) struct Descriptors {
    pub(crate) set: vk::DescriptorSetLayout,
    pub(crate) graphics: vk::PipelineLayout,
    pub(crate) compute: vk::PipelineLayout,
    pub(crate) offsets: Vec<usize>,
    pub(crate) set_len: usize,
    pub(crate) alignment: u64,
    pub(crate) heaps: [vk::DescriptorSetLayout; HEAP_SETS],
    pub(crate) resource_stride: usize,
    nothing: Vec<Descriptor>,
    sizes: vk::PhysicalDeviceDescriptorBufferPropertiesEXT<'static>,
    loader: ext::descriptor_buffer::Device,
}

pub(crate) const GRAPHICS_SETS: usize = 5;
pub(crate) const HEAP_SETS: usize = 4;

const HEAP_KINDS: [vk::DescriptorType; 6] = [
    vk::DescriptorType::SAMPLED_IMAGE,
    vk::DescriptorType::STORAGE_IMAGE,
    vk::DescriptorType::UNIFORM_TEXEL_BUFFER,
    vk::DescriptorType::STORAGE_TEXEL_BUFFER,
    vk::DescriptorType::UNIFORM_BUFFER,
    vk::DescriptorType::STORAGE_BUFFER,
];

fn heap_layouts(
    device: &ash::Device,
    loader: &ext::descriptor_buffer::Device,
) -> Result<([vk::DescriptorSetLayout; HEAP_SETS], usize), Error> {
    const MOST_RESOURCES: u32 = 1_000_000;
    const MOST_SAMPLERS: u32 = 4000;
    let layout = |kind: vk::DescriptorType, count: u32| {
        let bindings = [vk::DescriptorSetLayoutBinding::default()
            .descriptor_type(kind)
            .descriptor_count(count)
            .stage_flags(vk::ShaderStageFlags::ALL)];
        let lists = [vk::MutableDescriptorTypeListEXT::default().descriptor_types(&HEAP_KINDS)];
        let mut mutable =
            vk::MutableDescriptorTypeCreateInfoEXT::default().mutable_descriptor_type_lists(&lists);
        let flags = [if count > 1 {
            vk::DescriptorBindingFlags::VARIABLE_DESCRIPTOR_COUNT
        } else {
            vk::DescriptorBindingFlags::empty()
        }];
        let mut length =
            vk::DescriptorSetLayoutBindingFlagsCreateInfo::default().binding_flags(&flags);
        let mut information = vk::DescriptorSetLayoutCreateInfo::default()
            .flags(vk::DescriptorSetLayoutCreateFlags::DESCRIPTOR_BUFFER_EXT)
            .bindings(&bindings)
            .push_next(&mut length);
        if kind == vk::DescriptorType::MUTABLE_EXT {
            information = information.push_next(&mut mutable);
        }
        unsafe { device.create_descriptor_set_layout(&information, None) }
    };
    let one = layout(vk::DescriptorType::MUTABLE_EXT, 1)?;
    let stride = unsafe { loader.get_descriptor_set_layout_size(one) } as usize;
    unsafe { device.destroy_descriptor_set_layout(one, None) };
    let resources = layout(vk::DescriptorType::MUTABLE_EXT, MOST_RESOURCES)?;
    let whole = unsafe { loader.get_descriptor_set_layout_size(resources) } as usize;
    tracing::debug!(
        stride,
        step = whole / MOST_RESOURCES as usize,
        "heap descriptors"
    );
    let sets = [
        resources,
        layout(vk::DescriptorType::SAMPLER, MOST_SAMPLERS)?,
        layout(vk::DescriptorType::STORAGE_BUFFER, 1)?,
        layout(vk::DescriptorType::MUTABLE_EXT, MOST_RESOURCES)?,
    ];
    Ok((sets, whole / MOST_RESOURCES as usize))
}

impl Descriptors {
    pub(super) fn new(
        gpu: &Gpu,
        device: &ash::Device,
        loader: &ext::descriptor_buffer::Device,
    ) -> Result<Self, Error> {
        let bindings: Vec<_> = Slot::all()
            .map(|slot| {
                vk::DescriptorSetLayoutBinding::default()
                    .binding(slot.binding())
                    .descriptor_type(Self::kind_of(slot))
                    .descriptor_count(1)
                    .stage_flags(vk::ShaderStageFlags::ALL)
            })
            .collect();
        let information = vk::DescriptorSetLayoutCreateInfo::default()
            .flags(vk::DescriptorSetLayoutCreateFlags::DESCRIPTOR_BUFFER_EXT)
            .bindings(&bindings);
        let set = unsafe { device.create_descriptor_set_layout(&information, None)? };
        let pipeline = |sets: &[vk::DescriptorSetLayout]| {
            let information = vk::PipelineLayoutCreateInfo::default().set_layouts(sets);
            unsafe { device.create_pipeline_layout(&information, None) }
        };
        let mut sizes = vk::PhysicalDeviceDescriptorBufferPropertiesEXT::default();
        let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut sizes);
        unsafe {
            gpu.instance
                .get_physical_device_properties2(gpu.physical, &mut properties);
        }
        sizes.p_next = std::ptr::null_mut();
        tracing::debug!(?sizes, "descriptor sizes");
        let (heaps, resource_stride) = heap_layouts(device, loader)?;
        let mut all = Self {
            heaps,
            resource_stride,
            nothing: Vec::new(),
            graphics: pipeline(&[set; GRAPHICS_SETS])?,
            compute: pipeline(&[set])?,
            offsets: (0..bindings.len() as u32)
                .map(|binding| unsafe {
                    loader.get_descriptor_set_layout_binding_offset(set, binding) as usize
                })
                .collect(),
            set_len: unsafe { loader.get_descriptor_set_layout_size(set) } as usize,
            alignment: sizes.descriptor_buffer_offset_alignment,
            set,
            sizes,
            loader: loader.clone(),
        };
        let undefined = vk::Format::UNDEFINED;
        let none = vk::ImageView::null();
        all.nothing = vec![
            all.buffer(vk::DescriptorType::UNIFORM_BUFFER, 0, 0, undefined),
            all.image(vk::DescriptorType::SAMPLED_IMAGE, none),
            all.image(vk::DescriptorType::STORAGE_IMAGE, none),
            all.buffer(vk::DescriptorType::UNIFORM_TEXEL_BUFFER, 0, 0, undefined),
            all.buffer(vk::DescriptorType::STORAGE_TEXEL_BUFFER, 0, 0, undefined),
            all.buffer(vk::DescriptorType::STORAGE_BUFFER, 0, 0, undefined),
        ];
        Ok(all)
    }

    pub(crate) fn kind_of(slot: Slot) -> vk::DescriptorType {
        match slot {
            Slot::Constants(_) => vk::DescriptorType::UNIFORM_BUFFER,
            Slot::Sampler(_) => vk::DescriptorType::SAMPLER,
            Slot::Texture(_) => vk::DescriptorType::SAMPLED_IMAGE,
            Slot::Texels(_) => vk::DescriptorType::UNIFORM_TEXEL_BUFFER,
            Slot::OpenTexture(_) => vk::DescriptorType::STORAGE_IMAGE,
            Slot::OpenTexels(_) => vk::DescriptorType::STORAGE_TEXEL_BUFFER,
            Slot::Memory(_) | Slot::OpenMemory(_) | Slot::Counter(_) => {
                vk::DescriptorType::STORAGE_BUFFER
            }
        }
    }

    pub(crate) fn nothing(&self, kind: vk::DescriptorType) -> &Descriptor {
        let index = match kind {
            vk::DescriptorType::UNIFORM_BUFFER => 0,
            vk::DescriptorType::SAMPLED_IMAGE => 1,
            vk::DescriptorType::STORAGE_IMAGE => 2,
            vk::DescriptorType::UNIFORM_TEXEL_BUFFER => 3,
            vk::DescriptorType::STORAGE_TEXEL_BUFFER => 4,
            _ => 5,
        };
        &self.nothing[index]
    }

    pub(crate) fn len_of(&self, kind: vk::DescriptorType) -> usize {
        match kind {
            vk::DescriptorType::SAMPLER => self.sizes.sampler_descriptor_size,
            vk::DescriptorType::SAMPLED_IMAGE => self.sizes.sampled_image_descriptor_size,
            vk::DescriptorType::STORAGE_IMAGE => self.sizes.storage_image_descriptor_size,
            vk::DescriptorType::UNIFORM_TEXEL_BUFFER => {
                self.sizes.robust_uniform_texel_buffer_descriptor_size
            }
            vk::DescriptorType::STORAGE_TEXEL_BUFFER => {
                self.sizes.robust_storage_texel_buffer_descriptor_size
            }
            vk::DescriptorType::UNIFORM_BUFFER => self.sizes.robust_uniform_buffer_descriptor_size,
            _ => self.sizes.robust_storage_buffer_descriptor_size,
        }
    }

    fn describe(&self, kind: vk::DescriptorType, data: vk::DescriptorDataEXT) -> Descriptor {
        let len = self.len_of(kind);
        let information = vk::DescriptorGetInfoEXT::default().ty(kind).data(data);
        Descriptor::written(len, |bytes| unsafe {
            self.loader.get_descriptor(&information, bytes);
        })
    }

    pub(crate) fn buffer(
        &self,
        kind: vk::DescriptorType,
        address: u64,
        len: u64,
        format: vk::Format,
    ) -> Descriptor {
        let at = vk::DescriptorAddressInfoEXT::default()
            .address(address)
            .range(if address == 0 { vk::WHOLE_SIZE } else { len })
            .format(format);
        let pointer = if address == 0 {
            std::ptr::null()
        } else {
            std::ptr::from_ref(&at)
        };
        let data = match kind {
            vk::DescriptorType::UNIFORM_BUFFER => vk::DescriptorDataEXT {
                p_uniform_buffer: pointer,
            },
            vk::DescriptorType::UNIFORM_TEXEL_BUFFER => vk::DescriptorDataEXT {
                p_uniform_texel_buffer: pointer,
            },
            vk::DescriptorType::STORAGE_TEXEL_BUFFER => vk::DescriptorDataEXT {
                p_storage_texel_buffer: pointer,
            },
            _ => vk::DescriptorDataEXT {
                p_storage_buffer: pointer,
            },
        };
        self.describe(kind, data)
    }

    pub(crate) fn image(&self, kind: vk::DescriptorType, view: vk::ImageView) -> Descriptor {
        let image = vk::DescriptorImageInfo::default()
            .image_view(view)
            .image_layout(vk::ImageLayout::GENERAL);
        let pointer = if view == vk::ImageView::null() {
            std::ptr::null()
        } else {
            std::ptr::from_ref(&image)
        };
        let data = if kind == vk::DescriptorType::STORAGE_IMAGE {
            vk::DescriptorDataEXT {
                p_storage_image: pointer,
            }
        } else {
            vk::DescriptorDataEXT {
                p_sampled_image: pointer,
            }
        };
        self.describe(kind, data)
    }

    pub(crate) fn sampler(&self, sampler: &vk::Sampler) -> Descriptor {
        self.describe(
            vk::DescriptorType::SAMPLER,
            vk::DescriptorDataEXT { p_sampler: sampler },
        )
    }

    pub(crate) fn layouts(&self) -> [vk::DescriptorSetLayout; GRAPHICS_SETS] {
        [self.set; GRAPHICS_SETS]
    }
}

impl Device {
    pub(crate) fn bind_descriptor_buffer(&self, commands: vk::CommandBuffer, address: u64) {
        let bindings = [vk::DescriptorBufferBindingInfoEXT::default()
            .address(address)
            .usage(
                vk::BufferUsageFlags::RESOURCE_DESCRIPTOR_BUFFER_EXT
                    | vk::BufferUsageFlags::SAMPLER_DESCRIPTOR_BUFFER_EXT,
            )];
        unsafe {
            self.descriptor_buffers
                .cmd_bind_descriptor_buffers(commands, &bindings);
        }
    }
}
