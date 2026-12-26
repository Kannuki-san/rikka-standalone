use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use ash::vk;
use rikka_nt_abi::NtStatus;
use rikka_nt_kernel::subsystem::User;
use rikka_nt_shader::legacy::{LegacyShader, Shape};
use rikka_nt_shader::{Adaptation, Binding, Compiled, Interface, Slot, Stage, StreamOutput};
use rikka_sync::{Mutex, WorkQueue};

use crate::driver::dump_shader;
use crate::driver::fields::{Address, requests};
use crate::driver::stage_flags;
use crate::gpu::{Descriptors, Device, Error};
use crate::kmt::structures;

requests! {
    CreateWithStreams {
        code: Address,
        entries: Address,
        entry_count: u32,
        strides: Address,
        stride_count: u32,
        rasterized: u32,
    }
}

structures! {
    StreamEntry {
        stream: u32,
        slot: u32,
        register: u32,
        mask: u32,
    }
}

#[derive(Clone, Copy, Debug)]
pub(in crate::driver) struct Used {
    pub(in crate::driver) register: u32,
    pub(in crate::driver) kind: vk::DescriptorType,
    pub(in crate::driver) at: usize,
    pub(in crate::driver) shape: Option<Shape>,
}

#[derive(Clone, Debug, Default)]
pub(in crate::driver) struct Uses {
    pub(in crate::driver) constants: Vec<Used>,
    pub(in crate::driver) samplers: Vec<Used>,
    pub(in crate::driver) resources: Vec<Used>,
    pub(in crate::driver) unordered: Vec<Used>,
    pub(in crate::driver) counters: Vec<Used>,
    pub(in crate::driver) has_texels: bool,
    pub(in crate::driver) len: usize,
}

impl Uses {
    fn new(device: &Device, compiled: &Compiled) -> Self {
        let descriptors = &device.descriptors;
        let mut uses = Self::default();
        let mut len = 0;
        let mut used = |slot: fn(u32) -> Slot, register: u32| {
            let slot = slot(register);
            let kind = Descriptors::kind_of(slot);
            let at = descriptors.offsets[slot.binding() as usize];
            len = len.max(at + descriptors.len_of(kind));
            Used {
                register,
                kind,
                at,
                shape: compiled.shapes.get(&register).copied(),
            }
        };
        let registers = |mask: u64| (0..u64::BITS).filter(move |bit| mask & 1 << bit != 0);
        for register in registers(compiled.constant_buffers.into()) {
            uses.constants.push(used(Slot::Constants, register));
        }
        for register in registers(compiled.samplers.into()) {
            uses.samplers.push(used(Slot::Sampler, register));
        }
        for (register, binding) in &compiled.resources {
            let slot = match binding {
                Binding::Memory => Slot::Memory,
                Binding::Typed {
                    is_buffer: true, ..
                } => Slot::Texels,
                Binding::Typed { .. } => Slot::Texture,
            };
            uses.resources.push(used(slot, *register));
        }
        for (register, binding) in &compiled.unordered {
            let slot = match binding {
                Binding::Memory => Slot::OpenMemory,
                Binding::Typed {
                    is_buffer: true, ..
                } => Slot::OpenTexels,
                Binding::Typed { .. } => Slot::OpenTexture,
            };
            uses.unordered.push(used(slot, *register));
        }
        for register in registers(compiled.counters) {
            uses.counters.push(used(Slot::Counter, register));
        }
        uses.len = len;
        let mut views = uses.resources.iter().chain(&uses.unordered);
        uses.has_texels = views.any(|used| {
            matches!(
                used.kind,
                vk::DescriptorType::UNIFORM_TEXEL_BUFFER | vk::DescriptorType::STORAGE_TEXEL_BUFFER
            )
        });
        uses
    }
}

pub(in crate::driver) fn read_streams(
    asked: &CreateWithStreams,
) -> Result<Vec<StreamOutput>, NtStatus> {
    const GAP: u32 = u32::MAX;
    let entries = User::<StreamEntry>::new(asked.entries.0);
    let strides = User::<u32>::new(asked.strides.0);
    let mut offsets = [0; 4];
    let mut outputs = Vec::new();
    for index in 0..asked.entry_count as usize {
        let entry = entries.at(index).read()?;
        let slot = entry.slot as usize & 3;
        let len = (entry.mask & 0xf).count_ones() * 4;
        if entry.register != GAP {
            outputs.push(StreamOutput {
                stream: entry.stream,
                buffer: entry.slot,
                stride: if entry.slot < asked.stride_count {
                    strides.at(slot).read()?
                } else {
                    0
                },
                offset: offsets[slot],
                register: entry.register,
                mask: entry.mask as u8,
            });
        }
        offsets[slot] += len;
    }
    Ok(outputs)
}

#[derive(Clone, Copy, Debug)]
pub(in crate::driver) enum Program {
    Object(vk::ShaderEXT),
    Pipeline(vk::Pipeline),
}

#[derive(Debug)]
pub(in crate::driver) struct Made {
    pub(in crate::driver) program: Program,
    pub(in crate::driver) uses: Uses,
}

impl Made {
    fn new(device: &Device, source: &Source) -> Result<Self, Error> {
        let compiled = source.code.compile(device)?;
        let uses = Uses::new(device, &compiled);
        if compiled.stage == Stage::Compute {
            let layout = device.descriptors.compute;
            let pipeline = device.compute_pipeline(&compiled.spirv, layout, None)?;
            return Ok(Self {
                program: Program::Pipeline(pipeline),
                uses,
            });
        }
        let bytes: &[u8] = unsafe {
            std::slice::from_raw_parts(
                compiled.spirv.as_ptr().cast(),
                compiled.spirv.len() * size_of::<u32>(),
            )
        };
        let layouts = device.descriptors.layouts();
        let next = match compiled.stage {
            Stage::Vertex => {
                vk::ShaderStageFlags::TESSELLATION_CONTROL
                    | vk::ShaderStageFlags::GEOMETRY
                    | vk::ShaderStageFlags::FRAGMENT
            }
            Stage::Hull => vk::ShaderStageFlags::TESSELLATION_EVALUATION,
            Stage::Domain => vk::ShaderStageFlags::GEOMETRY | vk::ShaderStageFlags::FRAGMENT,
            Stage::Geometry => vk::ShaderStageFlags::FRAGMENT,
            _ => vk::ShaderStageFlags::empty(),
        };
        let information = [vk::ShaderCreateInfoEXT::default()
            .stage(stage_flags(compiled.stage))
            .next_stage(next)
            .code_type(vk::ShaderCodeTypeEXT::SPIRV)
            .code(bytes)
            .name(c"main")
            .set_layouts(&layouts)];
        let made = unsafe { device.shaders.create_shaders(&information, None) };
        let raw = made.map_err(|(_, error)| error)?[0];
        Ok(Self {
            program: Program::Object(raw),
            uses,
        })
    }
}

#[derive(Clone, Debug)]
enum Code {
    Contained {
        words: Vec<u32>,
        interface: Interface,
        adaptation: Adaptation,
    },
    Legacy(LegacyShader),
}

impl Code {
    fn compile(&self, device: &Device) -> Result<Compiled, Error> {
        let (words, compiled) = match self {
            Self::Contained {
                words,
                interface,
                adaptation,
            } => {
                let compiled =
                    rikka_nt_shader::compile(words, interface, adaptation, device.processor())?;
                (words.as_slice(), compiled)
            }
            Self::Legacy(shader) => {
                let words = shader.code().map_or(&[][..], |code| code.tokens());
                (words, shader.compile()?)
            }
        };
        dump_shader(words, &compiled.spirv, compiled.stage);
        Ok(compiled)
    }
}

#[derive(Debug)]
struct Source {
    device: &'static Device,
    code: Code,
    made: OnceLock<Option<Made>>,
}

impl Source {
    fn made(&self) -> Option<&Made> {
        self.made
            .get_or_init(|| {
                Made::new(self.device, self)
                    .inspect_err(|error| tracing::error!("failed to make shader: {error}"))
                    .ok()
            })
            .as_ref()
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        if let Some(Some(made)) = self.made.get() {
            unsafe {
                match made.program {
                    Program::Object(raw) => self.device.shaders.destroy_shader(raw, None),
                    Program::Pipeline(raw) => self.device.raw.destroy_pipeline(raw, None),
                }
            }
        }
    }
}

fn make_ahead(source: Arc<Source>) {
    static WAITING: WorkQueue<VecDeque<Arc<Source>>> = WorkQueue::new(VecDeque::new());
    const NAME: &str = "rikka-nt-shaders";
    const LEFT_TO_PROGRAM: usize = 2;
    let most = std::thread::available_parallelism().map_or(1, |count| {
        count.get().saturating_sub(LEFT_TO_PROGRAM).max(1)
    });
    let started = WAITING.submit(
        most,
        |waiting| waiting.push_back(source),
        || {
            let serve = || {
                WAITING.serve(|source| {
                    source.made();
                });
            };
            rikka_nt_shared::spawn(std::thread::Builder::new().name(NAME.to_owned()), serve)
                .map(drop)
        },
    );
    if let Err(error) = started {
        tracing::warn!("failed to start shader thread: {}", error.source);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::driver) struct Capture {
    pub(in crate::driver) streams: Vec<StreamOutput>,
    pub(in crate::driver) drawn: Option<u32>,
}

#[derive(Debug)]
pub(in crate::driver) struct Shader {
    pub(in crate::driver) stage: Stage,
    pub(in crate::driver) number: u64,
    source: Option<Arc<Source>>,
    pub(in crate::driver) capture: Option<Capture>,
    adapted: Mutex<Vec<(Adaptation, Box<Self>)>>,
}

impl Shader {
    pub(in crate::driver) fn new(
        device: &'static Device,
        code: Vec<u32>,
        interface: Interface,
        capture: Option<Capture>,
    ) -> Result<Self, Error> {
        let adaptation = Adaptation {
            streams: capture
                .as_ref()
                .map_or_else(Vec::new, |capture| capture.streams.clone()),
            ..Adaptation::default()
        };
        let made = Self::with(device, code, interface, adaptation)?;
        Ok(Self { capture, ..made })
    }

    fn with(
        device: &'static Device,
        words: Vec<u32>,
        interface: Interface,
        adaptation: Adaptation,
    ) -> Result<Self, Error> {
        let stage = rikka_nt_shader::stage_of(&words)?;
        tracing::debug!(?stage, ?interface, "shader");
        let code = Code::Contained {
            words,
            interface,
            adaptation,
        };
        Ok(Self::of_code(device, stage, code))
    }

    pub(in crate::driver) fn legacy(device: &'static Device, shader: LegacyShader) -> Self {
        Self::of_code(device, shader.stage(), Code::Legacy(shader))
    }

    fn of_code(device: &'static Device, stage: Stage, code: Code) -> Self {
        let source = Arc::new(Source {
            device,
            code,
            made: OnceLock::new(),
        });
        make_ahead(source.clone());
        Self {
            stage,
            source: Some(source),
            capture: None,
            number: next_number(),
            adapted: Mutex::default(),
        }
    }

    pub(in crate::driver) fn capturing_only(capture: Capture) -> Self {
        Self {
            stage: Stage::Geometry,
            source: None,
            capture: Some(capture),
            number: next_number(),
            adapted: Mutex::default(),
        }
    }

    pub(in crate::driver) fn made(&self) -> Option<&Made> {
        self.source.as_ref()?.made()
    }

    pub(in crate::driver) fn only_captures(&self) -> bool {
        self.source.is_none()
    }

    pub(in crate::driver) fn adapted(&'static self, to: &Adaptation) -> Option<&'static Self> {
        let source = self.source.as_ref()?;
        let Code::Contained {
            words,
            interface,
            adaptation,
        } = &source.code
        else {
            return Some(self);
        };
        if adaptation == to {
            return Some(self);
        }
        let mut adapted = self.adapted.lock();
        let known = adapted.iter().position(|(known, _)| known == to);
        let index = if let Some(index) = known {
            index
        } else {
            let (words, interface) = (words.clone(), interface.clone());
            let made = Self::with(source.device, words, interface, to.clone());
            adapted.push((to.clone(), Box::new(made.ok()?)));
            adapted.len() - 1
        };
        Some(unsafe { &*std::ptr::from_ref(&*adapted[index].1) })
    }

    pub(in crate::driver) fn numbers(&self) -> Vec<u64> {
        let adapted = self.adapted.lock();
        let others = adapted.iter().map(|(_, shader)| shader.number);
        others.chain([self.number]).collect()
    }

    pub(in crate::driver) fn spirv(&self) -> Result<Vec<u32>, Error> {
        let source = self.source.as_ref().ok_or(Error::NoGpu)?;
        Ok(source.code.compile(source.device)?.spirv)
    }
}

fn next_number() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}
