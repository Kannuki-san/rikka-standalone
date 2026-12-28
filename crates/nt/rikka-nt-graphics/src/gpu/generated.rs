use std::ffi::{CStr, c_void};

use ash::vk;

use super::{Binding, Error};

pub(crate) const EXTENSION: &CStr = c"VK_EXT_device_generated_commands";

const FEATURES: i32 = 1_000_572_000;
const MEMORY_REQUIREMENTS: i32 = 1_000_572_002;
const GENERATED_COMMANDS: i32 = 1_000_572_004;
const LAYOUT: i32 = 1_000_572_006;
const TOKEN: i32 = 1_000_572_007;
const PIPELINE: i32 = 1_000_572_013;

#[repr(C)]
pub(crate) struct Features {
    kind: vk::StructureType,
    pub(crate) next: *mut c_void,
    is_on: vk::Bool32,
    takes_dynamic_layouts: vk::Bool32,
}

impl Features {
    pub(crate) fn new() -> Self {
        Self {
            kind: vk::StructureType::from_raw(FEATURES),
            next: std::ptr::null_mut(),
            is_on: vk::TRUE,
            takes_dynamic_layouts: vk::FALSE,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Token {
    PushConstants(vk::PushConstantRange),
    SequenceIndex(vk::PushConstantRange),
    IndexBuffer,
    VertexBuffer(u32),
    DrawIndexed,
    Draw,
    Dispatch,
    DrawMeshes,
}

#[repr(C)]
struct RawToken {
    kind: vk::StructureType,
    next: *const c_void,
    token: u32,
    data: *const c_void,
    offset: u32,
}

#[repr(C)]
struct CreateLayout {
    kind: vk::StructureType,
    next: *const c_void,
    flags: u32,
    stages: vk::ShaderStageFlags,
    stride: u32,
    pipeline_layout: vk::PipelineLayout,
    token_count: u32,
    tokens: *const RawToken,
}

#[repr(C)]
struct WithPipeline {
    kind: vk::StructureType,
    next: *mut c_void,
    pipeline: vk::Pipeline,
}

#[repr(C)]
struct AskRequirements {
    kind: vk::StructureType,
    next: *const c_void,
    execution_set: u64,
    layout: u64,
    most_sequences: u32,
    most_draws: u32,
}

#[repr(C)]
struct Commands {
    kind: vk::StructureType,
    next: *const c_void,
    stages: vk::ShaderStageFlags,
    execution_set: u64,
    layout: u64,
    address: u64,
    len: u64,
    preprocess_address: u64,
    preprocess_len: u64,
    most_sequences: u32,
    count_address: u64,
    most_draws: u32,
}

type CreateLayoutFunction = unsafe extern "system" fn(
    vk::Device,
    *const CreateLayout,
    *const c_void,
    *mut u64,
) -> vk::Result;
type DestroyLayoutFunction = unsafe extern "system" fn(vk::Device, u64, *const c_void);
type RequirementsFunction =
    unsafe extern "system" fn(vk::Device, *const AskRequirements, *mut vk::MemoryRequirements2<'_>);
type ExecuteFunction = unsafe extern "system" fn(vk::CommandBuffer, vk::Bool32, *const Commands);
type PreprocessFunction =
    unsafe extern "system" fn(vk::CommandBuffer, *const Commands, vk::CommandBuffer);

pub(crate) struct Generated {
    device: vk::Device,
    create_layout: CreateLayoutFunction,
    destroy_layout: DestroyLayoutFunction,
    requirements: RequirementsFunction,
    preprocess: PreprocessFunction,
    execute: ExecuteFunction,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Sequence {
    raw: [u64; 2],
    stages: vk::ShaderStageFlags,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Run {
    pub(crate) sequence: &'static Sequence,
    pub(crate) pipeline: vk::Pipeline,
    pub(crate) stored: Stored,
    pub(crate) scratch: (u64, u64),
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Stored {
    pub(crate) address: u64,
    pub(crate) len: u64,
    pub(crate) most: u32,
    pub(crate) count_address: u64,
}

impl Generated {
    pub(crate) fn load(instance: &ash::Instance, device: &ash::Device) -> Option<Self> {
        let find = |name: &CStr| unsafe {
            (instance.fp_v1_0().get_device_proc_addr)(device.handle(), name.as_ptr())
        };
        unsafe {
            Some(Self {
                device: device.handle(),
                create_layout: std::mem::transmute::<
                    unsafe extern "system" fn(),
                    CreateLayoutFunction,
                >(find(c"vkCreateIndirectCommandsLayoutEXT")?),
                destroy_layout: std::mem::transmute::<
                    unsafe extern "system" fn(),
                    DestroyLayoutFunction,
                >(find(c"vkDestroyIndirectCommandsLayoutEXT")?),
                requirements: std::mem::transmute::<
                    unsafe extern "system" fn(),
                    RequirementsFunction,
                >(find(
                    c"vkGetGeneratedCommandsMemoryRequirementsEXT",
                )?),
                preprocess: std::mem::transmute::<unsafe extern "system" fn(), PreprocessFunction>(
                    find(c"vkCmdPreprocessGeneratedCommandsEXT")?,
                ),
                execute: std::mem::transmute::<unsafe extern "system" fn(), ExecuteFunction>(find(
                    c"vkCmdExecuteGeneratedCommandsEXT",
                )?),
            })
        }
    }

    pub(crate) fn sequence(
        &self,
        stages: vk::ShaderStageFlags,
        stride: u32,
        binding: Option<Binding<'_>>,
        tokens: &[(Token, u32)],
    ) -> Result<Sequence, Error> {
        const DXGI_FORMATS: u32 = 2;
        const DRAW_MESHES: u32 = 1_000_328_000;
        const PUSH_DATA: u32 = 1_000_135_000;
        const PUSH_DATA_INDEX: u32 = 1_000_135_001;
        const USAGES: [u32; 2] = [0, 1];
        let (push, push_index) = match binding {
            Some(Binding::Heaps(_)) => (PUSH_DATA, PUSH_DATA_INDEX),
            _ => (1, 2),
        };
        let layout = binding.map_or(vk::PipelineLayout::null(), Binding::layout);
        let raw_tokens: Vec<RawToken> = tokens
            .iter()
            .map(|(token, offset)| {
                let (number, data): (u32, *const c_void) = match token {
                    Token::PushConstants(range) => (push, std::ptr::from_ref(range).cast()),
                    Token::SequenceIndex(range) => (push_index, std::ptr::from_ref(range).cast()),
                    Token::IndexBuffer => (3, std::ptr::from_ref(&DXGI_FORMATS).cast()),
                    Token::VertexBuffer(slot) => (4, std::ptr::from_ref(slot).cast()),
                    Token::DrawIndexed => (5, std::ptr::null()),
                    Token::Draw => (6, std::ptr::null()),
                    Token::Dispatch => (9, std::ptr::null()),
                    Token::DrawMeshes => (DRAW_MESHES, std::ptr::null()),
                };
                RawToken {
                    kind: vk::StructureType::from_raw(TOKEN),
                    next: std::ptr::null(),
                    token: number,
                    data,
                    offset: *offset,
                }
            })
            .collect();
        let request = |flags: u32| CreateLayout {
            kind: vk::StructureType::from_raw(LAYOUT),
            next: std::ptr::null(),
            flags,
            stages,
            stride,
            pipeline_layout: layout,
            token_count: raw_tokens.len() as u32,
            tokens: raw_tokens.as_ptr(),
        };
        let mut raw = [0; USAGES.len()];
        for (flags, raw) in USAGES.into_iter().zip(&mut raw) {
            let request = request(flags);
            let made =
                unsafe { (self.create_layout)(self.device, &request, std::ptr::null(), raw) };
            made.result()?;
        }
        Ok(Sequence { raw, stages })
    }

    pub(crate) fn destroy(&self, sequence: Sequence) {
        for raw in sequence.raw {
            unsafe { (self.destroy_layout)(self.device, raw, std::ptr::null()) };
        }
    }

    pub(crate) fn scratch_len(
        &self,
        sequence: &Sequence,
        pipeline: vk::Pipeline,
        most: u32,
        is_ahead: bool,
    ) -> u64 {
        let with = WithPipeline {
            kind: vk::StructureType::from_raw(PIPELINE),
            next: std::ptr::null_mut(),
            pipeline,
        };
        let request = AskRequirements {
            kind: vk::StructureType::from_raw(MEMORY_REQUIREMENTS),
            next: std::ptr::from_ref(&with).cast(),
            execution_set: 0,
            layout: sequence.raw[usize::from(is_ahead)],
            most_sequences: most,
            most_draws: 1,
        };
        let mut answer = vk::MemoryRequirements2::default();
        unsafe { (self.requirements)(self.device, &request, &mut answer) };
        answer.memory_requirements.size
    }

    pub(crate) fn work_out(
        &self,
        commands: vk::CommandBuffer,
        run: &Run,
        state: vk::CommandBuffer,
    ) {
        run.describe(true, |request| unsafe {
            (self.preprocess)(commands, request, state);
        });
    }

    pub(crate) fn execute(&self, commands: vk::CommandBuffer, run: &Run, is_worked_out: bool) {
        run.describe(is_worked_out, |request| unsafe {
            (self.execute)(commands, is_worked_out.into(), request);
        });
    }
}

impl Run {
    fn describe(&self, is_ahead: bool, serve: impl FnOnce(&Commands)) {
        let Self {
            sequence, stored, ..
        } = self;
        let (scratch, scratch_len) = self.scratch;
        let with = WithPipeline {
            kind: vk::StructureType::from_raw(PIPELINE),
            next: std::ptr::null_mut(),
            pipeline: self.pipeline,
        };
        serve(&Commands {
            kind: vk::StructureType::from_raw(GENERATED_COMMANDS),
            next: std::ptr::from_ref(&with).cast(),
            stages: sequence.stages,
            execution_set: 0,
            layout: sequence.raw[usize::from(is_ahead)],
            address: stored.address,
            len: stored.len,
            preprocess_address: scratch,
            preprocess_len: scratch_len,
            most_sequences: stored.most,
            count_address: stored.count_address,
            most_draws: 1,
        });
    }
}

const _: () = assert!(size_of::<Commands>() == 96);
