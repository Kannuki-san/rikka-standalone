use std::ffi::c_void;

use rikka_nt_vulkan_registry::length_of;
use rikka_vulkan::vk;

#[derive(Debug, Default)]
pub(crate) struct Chain(Vec<Box<[u64]>>);

fn head(link: &[u64]) -> vk::BaseInStructure<'static> {
    unsafe { link.as_ptr().cast::<vk::BaseInStructure<'_>>().read() }
}

impl Chain {
    pub(crate) unsafe fn copy(mut next: *const c_void) -> Self {
        let mut links = Vec::new();
        while let Some(structure) = unsafe { next.cast::<vk::BaseInStructure<'_>>().as_ref() } {
            if let Some(len) = length_of(structure.s_type.as_raw()) {
                let mut link = vec![0_u64; len.div_ceil(size_of::<u64>())].into_boxed_slice();
                unsafe {
                    let to = link.as_mut_ptr().cast::<u8>();
                    std::ptr::copy_nonoverlapping(next.cast(), to, len);
                }
                links.push(link);
            } else {
                tracing::warn!(kind = ?structure.s_type, "unknown structure in a chain of Vulkan");
            }
            next = structure.p_next.cast();
        }
        Self(links)
    }

    fn position<T: vk::TaggedStructure>(&self) -> Option<usize> {
        let kind = T::STRUCTURE_TYPE;
        self.0.iter().position(|link| head(link).s_type == kind)
    }

    pub(crate) fn find<T: vk::TaggedStructure>(&mut self) -> Option<&mut T> {
        let at = self.position::<T>()?;
        Some(unsafe { &mut *self.0[at].as_mut_ptr().cast() })
    }

    pub(crate) fn remove<T: vk::TaggedStructure>(&mut self) -> Option<T> {
        let at = self.position::<T>()?;
        let link = self.0.remove(at);
        Some(unsafe { link.as_ptr().cast::<T>().read() })
    }

    pub(crate) fn push<T: vk::TaggedStructure>(&mut self, structure: T) {
        const { assert!(align_of::<T>() <= align_of::<u64>()) };
        let mut link = vec![0_u64; size_of::<T>().div_ceil(size_of::<u64>())].into_boxed_slice();
        unsafe { link.as_mut_ptr().cast::<T>().write(structure) };
        self.0.push(link);
    }

    pub(crate) fn link(&mut self) -> *const c_void {
        let mut next = std::ptr::null_mut();
        for link in self.0.iter_mut().rev() {
            let structure = link.as_mut_ptr().cast::<vk::BaseOutStructure<'_>>();
            unsafe { (*structure).p_next = next };
            next = structure;
        }
        next.cast_const().cast()
    }
}

pub(crate) unsafe fn chained<'a, T: vk::TaggedStructure>(
    mut next: *const c_void,
) -> Option<&'a mut T> {
    loop {
        let structure = unsafe { next.cast::<vk::BaseInStructure<'_>>().as_ref()? };
        if structure.s_type == T::STRUCTURE_TYPE {
            return unsafe { next.cast_mut().cast::<T>().as_mut() };
        }
        next = structure.p_next.cast();
    }
}
