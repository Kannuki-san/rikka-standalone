use std::arch::naked_asm;
use std::ffi::{CStr, c_void};

use ash::vk;
use rikka_file_format::{DecodeError, Reader, Writer};
use rikka_nt_shader_cache::{BinaryPart, DictionaryError, without_dictionary};

use super::Gpu;

pub(crate) const EXTENSION: &CStr = c"VK_KHR_pipeline_binary";

pub(super) const CAPTURES: u64 = 0x8000_0000;

const FEATURES: i32 = 1_000_483_000;
const CREATE: i32 = 1_000_483_001;
const USE: i32 = 1_000_483_002;
const KEY: i32 = 1_000_483_003;
const PROPERTIES: i32 = 1_000_483_004;
const RELEASE: i32 = 1_000_483_005;
const DATA: i32 = 1_000_483_006;
const DESCRIBED: i32 = 1_000_483_007;
const OWN_CACHE: i32 = 1_000_483_008;
const HANDLES: i32 = 1_000_483_009;
const LONGEST_KEY: usize = 32;

#[repr(C)]
pub(super) struct Features {
    kind: vk::StructureType,
    pub(super) next: *mut c_void,
    is_on: vk::Bool32,
}

impl Features {
    pub(super) fn new() -> Self {
        Self {
            kind: vk::StructureType::from_raw(FEATURES),
            next: std::ptr::null_mut(),
            is_on: vk::TRUE,
        }
    }
}

#[derive(Default)]
#[repr(C)]
struct Properties {
    kind: vk::StructureType,
    next: *mut c_void,
    has_own_cache: vk::Bool32,
    can_turn_off_own_cache: vk::Bool32,
    prefers_own_cache: vk::Bool32,
    has_precompiled_cache: vk::Bool32,
    compresses: vk::Bool32,
}

#[repr(C)]
pub(super) struct OwnCache {
    kind: vk::StructureType,
    pub(super) next: *const c_void,
    is_off: vk::Bool32,
}

impl OwnCache {
    pub(super) fn turned_off(gpu: &Gpu) -> Self {
        let mut told = Properties {
            kind: vk::StructureType::from_raw(PROPERTIES),
            next: std::ptr::null_mut(),
            ..Properties::default()
        };
        let mut properties = vk::PhysicalDeviceProperties2 {
            p_next: (&raw mut told).cast(),
            ..vk::PhysicalDeviceProperties2::default()
        };
        unsafe {
            gpu.instance
                .get_physical_device_properties2(gpu.physical, &mut properties);
        }
        Self {
            kind: vk::StructureType::from_raw(OWN_CACHE),
            next: std::ptr::null(),
            is_off: told.can_turn_off_own_cache,
        }
    }
}

#[repr(C)]
struct Described {
    kind: vk::StructureType,
    next: *const c_void,
}

#[derive(Clone, Copy)]
#[repr(C)]
struct Key {
    kind: vk::StructureType,
    next: *mut c_void,
    len: u32,
    bytes: [u8; LONGEST_KEY],
}

impl Key {
    fn new(told: &[u8]) -> Option<Self> {
        let mut bytes = [0; LONGEST_KEY];
        bytes.get_mut(..told.len())?.copy_from_slice(told);
        Some(Self {
            kind: vk::StructureType::from_raw(KEY),
            next: std::ptr::null_mut(),
            len: told.len() as u32,
            bytes,
        })
    }

    fn bytes(&self) -> &[u8] {
        &self.bytes[..LONGEST_KEY.min(self.len as usize)]
    }
}

#[repr(C)]
struct Data {
    len: usize,
    bytes: *const c_void,
}

#[repr(C)]
struct KeysAndData {
    count: u32,
    keys: *const Key,
    data: *const Data,
}

#[repr(C)]
struct Create {
    kind: vk::StructureType,
    next: *const c_void,
    given: *const KeysAndData,
    pipeline: vk::Pipeline,
    information: *const c_void,
}

#[repr(C)]
struct Handles {
    kind: vk::StructureType,
    next: *const c_void,
    count: u32,
    binaries: *mut u64,
}

#[repr(C)]
struct AskData {
    kind: vk::StructureType,
    next: *mut c_void,
    binary: u64,
}

#[repr(C)]
struct Release {
    kind: vk::StructureType,
    next: *mut c_void,
    pipeline: vk::Pipeline,
}

#[repr(C)]
pub(super) struct Use {
    kind: vk::StructureType,
    pub(super) next: *const c_void,
    count: u32,
    binaries: *const u64,
}

type CreateFunction =
    unsafe extern "system" fn(vk::Device, *const Create, *const c_void, *mut Handles) -> vk::Result;
type DestroyFunction = unsafe extern "system" fn(vk::Device, u64, *const c_void);
type KeyFunction = unsafe extern "system" fn(vk::Device, *const c_void, *mut Key) -> vk::Result;
type DataFunction = unsafe extern "system" fn(
    vk::Device,
    *const AskData,
    *mut Key,
    *mut usize,
    *mut c_void,
) -> vk::Result;
type ReleaseFunction =
    unsafe extern "system" fn(vk::Device, *const Release, *const c_void) -> vk::Result;

pub(crate) struct PipelineBinaries {
    device: vk::Device,
    create: CreateFunction,
    destroy: DestroyFunction,
    key: KeyFunction,
    data: DataFunction,
    release: ReleaseFunction,
}

pub(crate) struct Opened<'a> {
    owner: &'a PipelineBinaries,
    raw: Vec<u64>,
}

impl Opened<'_> {
    pub(super) fn information(&self) -> Use {
        Use {
            kind: vk::StructureType::from_raw(USE),
            next: std::ptr::null(),
            count: self.raw.len() as u32,
            binaries: self.raw.as_ptr(),
        }
    }
}

impl Drop for Opened<'_> {
    fn drop(&mut self) {
        for binary in &self.raw {
            unsafe { (self.owner.destroy)(self.owner.device, *binary, std::ptr::null()) };
        }
    }
}

#[unsafe(naked)]
unsafe extern "sysv64" fn ask_keeping_registers(
    device: vk::Device,
    described: *const c_void,
    key: *mut Key,
    ask: KeyFunction,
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

fn told(result: vk::Result) -> Result<(), vk::Result> {
    if result == vk::Result::SUCCESS {
        Ok(())
    } else {
        Err(result)
    }
}

impl PipelineBinaries {
    pub(super) fn load(instance: &ash::Instance, device: &ash::Device) -> Option<Self> {
        type Found = unsafe extern "system" fn();
        let find = |name: &CStr| unsafe {
            (instance.fp_v1_0().get_device_proc_addr)(device.handle(), name.as_ptr())
        };
        let create = find(c"vkCreatePipelineBinariesKHR")?;
        let destroy = find(c"vkDestroyPipelineBinaryKHR")?;
        let key = find(c"vkGetPipelineKeyKHR")?;
        let data = find(c"vkGetPipelineBinaryDataKHR")?;
        let release = find(c"vkReleaseCapturedPipelineDataKHR")?;
        unsafe {
            Some(Self {
                device: device.handle(),
                create: std::mem::transmute::<Found, CreateFunction>(create),
                destroy: std::mem::transmute::<Found, DestroyFunction>(destroy),
                key: std::mem::transmute::<Found, KeyFunction>(key),
                data: std::mem::transmute::<Found, DataFunction>(data),
                release: std::mem::transmute::<Found, ReleaseFunction>(release),
            })
        }
    }

    pub(super) fn driver_key(&self) -> Result<Vec<u8>, vk::Result> {
        self.ask_key(std::ptr::null())
    }

    pub(super) fn key_of(&self, information: *const c_void) -> Result<Vec<u8>, vk::Result> {
        let described = Described {
            kind: vk::StructureType::from_raw(DESCRIBED),
            next: information,
        };
        self.ask_key((&raw const described).cast())
    }

    fn ask_key(&self, described: *const c_void) -> Result<Vec<u8>, vk::Result> {
        let mut key = empty_key();
        told(unsafe { ask_keeping_registers(self.device, described, &raw mut key, self.key) })?;
        Ok(key.bytes().to_vec())
    }

    pub(crate) fn capture(&self, pipeline: vk::Pipeline) -> Result<Vec<u8>, CaptureError> {
        let bytes = self.read(pipeline);
        let release = Release {
            kind: vk::StructureType::from_raw(RELEASE),
            next: std::ptr::null_mut(),
            pipeline,
        };
        told(unsafe { (self.release)(self.device, &raw const release, std::ptr::null()) })?;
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

    fn part(&self, binary: u64) -> Result<BinaryPart, vk::Result> {
        let mut told = Part {
            key: empty_key(),
            len: 0,
        };
        self.ask_data(binary, &mut told, std::ptr::null_mut())?;
        let mut data = vec![0u8; told.len];
        self.ask_data(binary, &mut told, data.as_mut_ptr().cast())?;
        data.truncate(told.len);
        Ok(BinaryPart {
            key: told.key.bytes().to_vec(),
            data,
        })
    }

    fn ask_data(&self, binary: u64, part: &mut Part, to: *mut c_void) -> Result<(), vk::Result> {
        let ask = AskData {
            kind: vk::StructureType::from_raw(DATA),
            next: std::ptr::null_mut(),
            binary,
        };
        told(unsafe {
            (self.data)(
                self.device,
                &raw const ask,
                &raw mut part.key,
                &raw mut part.len,
                to,
            )
        })
    }

    pub(crate) fn open(&self, bytes: &[u8]) -> Option<Opened<'_>> {
        let (keys, data) = parse(bytes)
            .inspect_err(|error| tracing::debug!("failed to read kept shader: {error}"))
            .ok()?;
        let given = KeysAndData {
            count: keys.len() as u32,
            keys: keys.as_ptr(),
            data: data.as_ptr(),
        };
        let raw = self
            .create(vk::Pipeline::null(), Some(&given))
            .inspect_err(|error| tracing::debug!("driver refuses kept shader: {error}"))
            .ok()?;
        Some(Opened { owner: self, raw })
    }

    fn create(
        &self,
        pipeline: vk::Pipeline,
        given: Option<&KeysAndData>,
    ) -> Result<Vec<u64>, vk::Result> {
        let create = Create {
            kind: vk::StructureType::from_raw(CREATE),
            next: std::ptr::null(),
            given: given.map_or(std::ptr::null(), std::ptr::from_ref),
            pipeline,
            information: std::ptr::null(),
        };
        let mut handles = Handles {
            kind: vk::StructureType::from_raw(HANDLES),
            next: std::ptr::null(),
            count: given.map_or(0, |given| given.count),
            binaries: std::ptr::null_mut(),
        };
        let run = |handles: &mut Handles| {
            told(unsafe {
                (self.create)(self.device, &raw const create, std::ptr::null(), handles)
            })
        };
        if given.is_none() {
            run(&mut handles)?;
        }
        let mut raw = vec![0; handles.count as usize];
        handles.binaries = raw.as_mut_ptr();
        let made = run(&mut handles);
        raw.retain(|binary| *binary != 0);
        if made.is_err() {
            for binary in &raw {
                unsafe { (self.destroy)(self.device, *binary, std::ptr::null()) };
            }
        }
        made.map(|()| raw)
    }
}

struct Part {
    key: Key,
    len: usize,
}

fn empty_key() -> Key {
    Key {
        kind: vk::StructureType::from_raw(KEY),
        next: std::ptr::null_mut(),
        len: 0,
        bytes: [0; LONGEST_KEY],
    }
}

fn parse(bytes: &[u8]) -> Result<(Vec<Key>, Vec<Data>), DecodeError> {
    const LEAST_PART: usize = 2 * size_of::<u32>();
    let mut input = Reader::new(bytes);
    let count = input.count32(LEAST_PART)?;
    let (mut keys, mut all_data) = (Vec::with_capacity(count), Vec::with_capacity(count));
    for _ in 0..count {
        let key = Key::new(input.bytes()?);
        keys.push(key.ok_or(DecodeError::Malformed("key of a binary"))?);
        let data = input.bytes()?;
        all_data.push(Data {
            len: data.len(),
            bytes: data.as_ptr().cast(),
        });
    }
    input.finish()?;
    Ok((keys, all_data))
}
