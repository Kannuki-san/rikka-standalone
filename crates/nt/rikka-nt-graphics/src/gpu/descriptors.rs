use rikka_nt_shader::Slot;
use rikka_vulkan::vk;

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
            4 => copy::<4>(from, to),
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
