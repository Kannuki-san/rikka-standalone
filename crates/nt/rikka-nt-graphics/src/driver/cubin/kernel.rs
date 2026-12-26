use std::ffi::CStr;
use std::sync::Arc;

use ash::vk::{self, Handle as _};

use super::{Failure, cuda};
use crate::gpu::cuda::{Cuda, first_kernel};

/// Loads a program and returns its handle.
pub fn create_module(code: &[u8]) -> Result<u64, Failure> {
    Ok(load(code, false)?.as_raw())
}

fn load(code: &[u8], has_long_numbers: bool) -> Result<vk::CuModuleNVX, Failure> {
    if code.is_empty() {
        return Err(Failure::Invalid);
    }
    Ok(cuda()?.create_module(code, has_long_numbers)?)
}

pub fn destroy_module(module: u64) {
    if let Some(cuda) = Cuda::current() {
        cuda.destroy_module(vk::CuModuleNVX::from_raw(module));
    }
}

/// Finds a kernel of a program and returns its handle.
pub fn create_function(module: u64, name: &CStr) -> Result<u64, Failure> {
    let module = vk::CuModuleNVX::from_raw(module);
    Ok(cuda()?.create_function(module, name)?.as_raw())
}

pub fn destroy_function(function: u64) {
    if let Some(cuda) = Cuda::current() {
        cuda.destroy_function(vk::CuFunctionNVX::from_raw(function));
    }
}

/// A program with one kernel, as it is asked for.
#[derive(Clone, Copy, Debug)]
pub struct Shader<'a> {
    pub code: &'a [u8],
    /// The kernel, unless it is the only one.
    pub name: Option<&'a CStr>,
    pub block: [u32; 3],
    /// The bytes of memory the threads of a block share besides what the
    /// kernel says itself.
    pub shared_len: u32,
    /// Whether it knows images by numbers of 64 bits.
    pub has_long_numbers: bool,
}

#[derive(Debug)]
pub(super) struct Loaded {
    module: vk::CuModuleNVX,
    pub(super) function: vk::CuFunctionNVX,
    pub(super) block: [u32; 3],
    pub(super) shared_len: u32,
}

impl Drop for Loaded {
    fn drop(&mut self) {
        if let Some(cuda) = Cuda::current() {
            cuda.destroy_function(self.function);
            cuda.destroy_module(self.module);
        }
    }
}

/// Loads a program and returns the handle of its kernel.
pub fn create_shader(asked: &Shader<'_>) -> Result<u64, Failure> {
    let cuda = cuda()?;
    let only = match asked.name {
        Some(_) => None,
        None => first_kernel(asked.code),
    };
    let name = asked.name.or(only.as_deref()).ok_or(Failure::Invalid)?;
    let module = load(asked.code, asked.has_long_numbers)?;
    let function = cuda
        .create_function(module, name)
        .inspect_err(|_| cuda.destroy_module(module))?;
    let loaded = Arc::new(Loaded {
        module,
        function,
        block: asked.block,
        shared_len: asked.shared_len,
    });
    Ok(Arc::into_raw(loaded) as u64)
}

/// Gives a kernel back, which stays until everything started with it is done.
pub fn destroy_shader(shader: u64) {
    if shader != 0 {
        drop(unsafe { Arc::from_raw(shader as *const Loaded) });
    }
}

pub(super) fn loaded(shader: u64) -> Result<Arc<Loaded>, Failure> {
    if shader == 0 {
        return Err(Failure::Invalid);
    }
    let shader = shader as *const Loaded;
    unsafe {
        Arc::increment_strong_count(shader);
        Ok(Arc::from_raw(shader))
    }
}
