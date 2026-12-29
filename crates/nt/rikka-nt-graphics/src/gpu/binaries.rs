use std::arch::naked_asm;
use std::ffi::c_void;

use rikka_file_format::{DecodeError, Reader, Writer};
use rikka_nt_shader_cache::{BinaryPart, DictionaryError, without_dictionary};
use rikka_vulkan::vk;

use super::Gpu;

pub(crate) const EXTENSION: vk::Extension = vk::Extension::KhrPipelineBinary;

pub(super) fn own_cache_turned_off(
    gpu: &Gpu,
) -> vk::DevicePipelineBinaryInternalCacheControlKHR<'static> {
    let mut told = vk::PhysicalDevicePipelineBinaryPropertiesKHR::default();
    let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut told);
    unsafe {
        gpu.instance
            .get_physical_device_properties2(gpu.physical, &mut properties);
    }
    vk::DevicePipelineBinaryInternalCacheControlKHR::default()
        .disable_internal_cache(told.pipeline_binary_internal_cache_control.get())
}

pub(crate) struct PipelineBinaries {
    device: rikka_vulkan::Device,
}

pub(crate) struct Opened<'a> {
    owner: &'a PipelineBinaries,
    raw: Vec<vk::PipelineBinaryKHR>,
}

impl Opened<'_> {
    pub(super) fn information(&self) -> vk::PipelineBinaryInfoKHR<'_> {
        vk::PipelineBinaryInfoKHR::default().pipeline_binaries(&self.raw)
    }
}

impl Drop for Opened<'_> {
    fn drop(&mut self) {
        for binary in &self.raw {
            unsafe { self.owner.device.destroy_pipeline_binary(*binary) };
        }
    }
}

#[unsafe(naked)]
unsafe extern "sysv64" fn ask_keeping_registers(
    device: vk::Device,
    described: *const vk::PipelineCreateInfoKHR<'_>,
    key: *mut vk::PipelineBinaryKeyKHR<'_>,
    ask: vk::PFN_vkGetPipelineKeyKHR,
) -> vk::Result {
    naked_asm!(
        "push rbx",
        "push rbp",
        "push r12",
        "push r13",
        "push r14",
        "push r15",
        "sub rsp, 8",
        "call rcx",
        "add rsp, 8",
        "pop r15",
        "pop r14",
        "pop r13",
        "pop r12",
        "pop rbp",
        "pop rbx",
        "ret",
    )
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum CaptureError {
    #[error("Vulkan failed: {0:?}")]
    Call(vk::Result),
    #[error(transparent)]
    Dictionary(#[from] DictionaryError),
}

impl From<vk::Result> for CaptureError {
    fn from(result: vk::Result) -> Self {
        Self::Call(result)
    }
}

impl PipelineBinaries {
    pub(super) fn new(device: &rikka_vulkan::Device) -> Self {
        Self {
            device: device.clone(),
        }
    }

    pub(super) fn driver_key(&self) -> Result<Vec<u8>, vk::Result> {
        self.ask_key(std::ptr::null())
    }

    pub(super) fn key_of(&self, information: *const c_void) -> Result<Vec<u8>, vk::Result> {
        let described = vk::PipelineCreateInfoKHR {
            p_next: information.cast_mut(),
            ..Default::default()
        };
        self.ask_key(&raw const described)
    }

    fn ask_key(
        &self,
        described: *const vk::PipelineCreateInfoKHR<'_>,
    ) -> Result<Vec<u8>, vk::Result> {
        let mut key = vk::PipelineBinaryKeyKHR::default();
        let ask = self.device.commands().get_pipeline_key;
        let device = self.device.handle();
        unsafe { ask_keeping_registers(device, described, &raw mut key, ask) }.ok()?;
        Ok(bytes_of(&key).to_vec())
    }

    pub(crate) fn capture(&self, pipeline: vk::Pipeline) -> Result<Vec<u8>, CaptureError> {
        let bytes = self.read(pipeline);
        let release = vk::ReleaseCapturedPipelineDataInfoKHR::default().pipeline(pipeline);
        unsafe { self.device.release_captured_pipeline_data(&release)? };
        bytes
    }

    fn read(&self, pipeline: vk::Pipeline) -> Result<Vec<u8>, CaptureError> {
        let opened = Opened {
            owner: self,
            raw: self.create(pipeline, None)?,
        };
        let parts: Result<Vec<_>, vk::Result> =
            opened.raw.iter().map(|binary| self.part(*binary)).collect();
        let parts = without_dictionary(parts?)?;
        let mut bytes = Vec::new();
        let mut out = Writer::new(&mut bytes);
        out.count32(parts.len());
        for part in &parts {
            out.bytes(&part.key);
            out.bytes(&part.data);
        }
        Ok(bytes)
    }

    fn part(&self, binary: vk::PipelineBinaryKHR) -> Result<BinaryPart, vk::Result> {
        let asked = vk::PipelineBinaryDataInfoKHR::default().pipeline_binary(binary);
        let mut key = vk::PipelineBinaryKeyKHR::default();
        let data = unsafe { self.device.get_pipeline_binary_data(&asked, &mut key)? };
        Ok(BinaryPart {
            key: bytes_of(&key).to_vec(),
            data,
        })
    }

    pub(crate) fn open(&self, bytes: &[u8]) -> Option<Opened<'_>> {
        let (keys, data) = parse(bytes)
            .inspect_err(|error| tracing::debug!("failed to read kept shader: {error}"))
            .ok()?;
        let given = vk::PipelineBinaryKeysAndDataKHR::default()
            .pipeline_binary_keys(&keys)
            .pipeline_binary_data(&data);
        let raw = self
            .create(vk::Pipeline::null(), Some(&given))
            .inspect_err(|error| tracing::debug!("driver refuses kept shader: {error}"))
            .ok()?;
        Some(Opened { owner: self, raw })
    }

    fn create(
        &self,
        pipeline: vk::Pipeline,
        given: Option<&vk::PipelineBinaryKeysAndDataKHR<'_>>,
    ) -> Result<Vec<vk::PipelineBinaryKHR>, vk::Result> {
        let mut create = vk::PipelineBinaryCreateInfoKHR::default().pipeline(pipeline);
        if let Some(given) = given {
            create = create.keys_and_data_info(given);
        }
        let count = match given {
            Some(given) => given.binary_count,
            None => {
                let mut handles = vk::PipelineBinaryHandlesInfoKHR::default();
                unsafe {
                    self.device
                        .create_pipeline_binaries(&create, &mut handles)?
                };
                handles.pipeline_binary_count
            }
        };
        let mut raw = vec![vk::PipelineBinaryKHR::null(); count as usize];
        let mut handles = vk::PipelineBinaryHandlesInfoKHR::default().pipeline_binaries(&mut raw);
        let made = unsafe { self.device.create_pipeline_binaries(&create, &mut handles) };
        raw.retain(|binary| !binary.is_null());
        if made.is_err() {
            for binary in &raw {
                unsafe { self.device.destroy_pipeline_binary(*binary) };
            }
        }
        made.map(|()| raw)
    }
}

fn bytes_of<'a>(key: &'a vk::PipelineBinaryKeyKHR<'_>) -> &'a [u8] {
    &key.key[..key.key.len().min(key.key_size as usize)]
}

type Parts<'a> = (
    Vec<vk::PipelineBinaryKeyKHR<'a>>,
    Vec<vk::PipelineBinaryDataKHR<'a>>,
);

fn parse(bytes: &[u8]) -> Result<Parts<'_>, DecodeError> {
    const LEAST_PART: usize = 2 * size_of::<u32>();
    let mut input = Reader::new(bytes);
    let count = input.count32(LEAST_PART)?;
    let (mut keys, mut all_data) = (Vec::with_capacity(count), Vec::with_capacity(count));
    for _ in 0..count {
        let told = input.bytes()?;
        let mut key = vk::PipelineBinaryKeyKHR::default();
        key.key
            .get_mut(..told.len())
            .ok_or(DecodeError::Malformed("key of a binary"))?
            .copy_from_slice(told);
        key.key_size = told.len() as u32;
        keys.push(key);
        let data = input.bytes()?;
        all_data.push(vk::PipelineBinaryDataKHR {
            data_size: data.len(),
            p_data: data.as_ptr().cast_mut().cast(),
            ..Default::default()
        });
    }
    input.finish()?;
    Ok((keys, all_data))
}
