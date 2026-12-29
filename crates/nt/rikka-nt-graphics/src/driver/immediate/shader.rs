use std::collections::VecDeque;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use rikka_nt_abi::NtStatus;
use rikka_nt_kernel::subsystem::User;
use rikka_nt_shader::legacy::{LegacyShader, Shape};
use rikka_nt_shader::{
    Adaptation, Binding, Compiled, Component, Interface, Slot, Stage, StreamOutput,
};
use rikka_nt_shared::Private;
use rikka_sync::{Jobs, Mutex, WorkQueue};
use rikka_vulkan::vk;
use rustix::process::setpriority_process;

use super::program::{Made, Packed, Prepared, Turn};
use crate::driver::dump_shader;
use crate::driver::fields::{Address, requests};
use crate::driver::state::TARGETS;
use crate::gpu::{Device, Error, Mappings, kind_of, lines_of};
use crate::kmt::structures;

const NOTICED_WAIT: Duration = Duration::from_millis(1);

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
    slot: Slot,
    pub(in crate::driver) register: u32,
    pub(in crate::driver) kind: vk::DescriptorType,
    pub(in crate::driver) at: usize,
    pub(in crate::driver) shape: Option<Shape>,
    pub(in crate::driver) changes: bool,
}

#[derive(Clone, Debug, Default)]
pub(in crate::driver) struct Uses {
    pub(in crate::driver) constants: Vec<Used>,
    pub(in crate::driver) samplers: Vec<Used>,
    pub(in crate::driver) resources: Vec<Used>,
    pub(in crate::driver) unordered: Vec<Used>,
    pub(in crate::driver) counters: Vec<Used>,
    pub(in crate::driver) len: usize,
    pub(in crate::driver) lines: Vec<Range<usize>>,
}

impl Uses {
    pub(super) fn mappings(&self, device: &Device, stage: Stage) -> Mappings {
        let all = [
            &self.constants,
            &self.samplers,
            &self.resources,
            &self.unordered,
            &self.counters,
        ];
        let slots = all.into_iter().flatten().map(|used| used.slot);
        device.heaps.stage_mappings(stage, slots)
    }

    pub(super) fn has_changes(&self) -> bool {
        self.unordered.iter().any(|used| used.changes)
    }

    pub(super) fn new(device: &Device, compiled: &Compiled) -> Self {
        let mut uses = Self::default();
        let mut parts = Vec::new();
        let mut used = |slot: fn(u32) -> Slot, register: u32| {
            let slot = slot(register);
            let kind = kind_of(slot);
            let at = device.heaps.slots.at(slot);
            let len = match slot {
                Slot::Sampler(_) => size_of::<u32>(),
                _ => device.heaps.len_of(kind),
            };
            parts.push(at..at + len);
            Used {
                slot,
                register,
                kind,
                at,
                shape: compiled.shapes.get(&register).copied(),
                changes: false,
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
            uses.unordered.push(Used {
                changes: compiled.changed.contains(register),
                ..used(slot, *register)
            });
        }
        for register in registers(compiled.counters) {
            uses.counters.push(used(Slot::Counter, register));
        }
        uses.len = parts.iter().map(|part| part.end).max().unwrap_or_default();
        uses.lines = lines_of(parts.into_iter());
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
    packed: Mutex<Option<Packed>>,
    made: OnceLock<Option<Made>>,
}

fn told<T>(made: Result<T, Error>) -> Option<T> {
    made.inspect_err(|error| tracing::error!("failed to make shader: {error}"))
        .ok()
}

impl Source {
    fn made(&self) -> Option<&Made> {
        if let Some(made) = self.made.get() {
            return made.as_ref();
        }
        let begun = Instant::now();
        let mut packed = self.packed.lock();
        let was_ready = packed.is_some();
        let made = self.made.get_or_init(|| {
            let unpacked = packed
                .take()
                .and_then(|packed| packed.unpack_for_draw(self.device));
            unpacked.or_else(|| {
                let compiled = told(self.code.compile(self.device))?;
                told(Made::new(self.device, &compiled))
            })
        });
        let took = begun.elapsed();
        if took >= NOTICED_WAIT {
            tracing::debug!(?took, was_ready, "draw waited for a shader");
        }
        made.as_ref()
    }

    fn prepare(self: &Arc<Self>, turn: Turn) {
        let mut packed = self.packed.lock();
        if self.made.get().is_some() {
            return;
        }
        let prepared = { self.code.compile(self.device) }
            .and_then(|compiled| Prepared::new(self.device, &compiled, turn));
        match told(prepared) {
            Some(Prepared::Packed(prepared)) => *packed = Some(prepared),
            Some(Prepared::Made(made)) => _ = self.made.set(Some(made)),
            Some(Prepared::Later) => make_ahead(self.clone(), Turn::Second),
            None => _ = self.made.set(None),
        }
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        if let Some(Some(made)) = self.made.get() {
            made.destroy(self.device);
        }
    }
}

#[derive(Default)]
struct Preparations {
    first: VecDeque<Arc<Source>>,
    second: VecDeque<Arc<Source>>,
}

impl Preparations {
    const fn new() -> Self {
        Self {
            first: VecDeque::new(),
            second: VecDeque::new(),
        }
    }

    fn add(&mut self, source: Arc<Source>, turn: Turn) {
        let turns = match turn {
            Turn::First => &mut self.first,
            Turn::Second => &mut self.second,
        };
        turns.push_back(source);
    }
}

impl Jobs for Preparations {
    type Job = (Arc<Source>, Turn);

    fn waiting(&self) -> usize {
        self.first.len() + self.second.len()
    }

    fn take(&mut self) -> Option<Self::Job> {
        let first = self.first.pop_front().map(|source| (source, Turn::First));
        first.or_else(|| Some((self.second.pop_front()?, Turn::Second)))
    }
}

fn make_ahead(source: Arc<Source>, turn: Turn) {
    static WAITING: WorkQueue<Preparations> = WorkQueue::new(Preparations::new());
    const NAME: &str = "rikka-nt-shaders";
    const LEFT_TO_PROGRAM: usize = 2;
    const NICENESS: i32 = 15;
    let most = std::thread::available_parallelism().map_or(1, |count| {
        count.get().saturating_sub(LEFT_TO_PROGRAM).max(1)
    });
    let started = WAITING.submit(
        most,
        |waiting| waiting.add(source, turn),
        || {
            let serve = || {
                let _private = Private::enter();
                if let Err(error) = setpriority_process(None, NICENESS) {
                    tracing::debug!("failed to lower priority of shader thread: {error}");
                }
                WAITING.serve(|(source, turn)| {
                    let is_wanted = Arc::strong_count(&source) > 1;
                    if is_wanted {
                        source.prepare(turn);
                    }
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
    outputs: [Option<Component>; TARGETS],
    adapted: Mutex<Vec<(Adaptation, Box<Self>)>>,
}

impl Shader {
    pub(in crate::driver) fn new(
        device: &'static Device,
        code: Vec<u32>,
        interface: Interface,
        capture: Option<Capture>,
    ) -> Result<Self, Error> {
        let outputs = outputs_of(rikka_nt_shader::stage_of(&code)?, &interface);
        let adaptation = Adaptation {
            streams: capture
                .as_ref()
                .map_or_else(Vec::new, |capture| capture.streams.clone()),
            targets: outputs.map(Option::unwrap_or_default),
            ..Adaptation::default()
        };
        let made = Self::with(device, code, interface, adaptation)?;
        Ok(Self {
            capture,
            outputs,
            ..made
        })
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
            packed: Mutex::default(),
            made: OnceLock::new(),
        });
        make_ahead(source.clone(), Turn::First);
        Self {
            stage,
            source: Some(source),
            capture: None,
            outputs: [None; TARGETS],
            number: next_number(),
            adapted: Mutex::default(),
        }
    }

    pub(in crate::driver) fn capturing_only(capture: Capture) -> Self {
        Self {
            stage: Stage::Geometry,
            source: None,
            capture: Some(capture),
            outputs: [None; TARGETS],
            number: next_number(),
            adapted: Mutex::default(),
        }
    }

    pub(in crate::driver) fn made(&self) -> Option<&Made> {
        self.source.as_ref()?.made()
    }

    pub(in crate::driver) fn targets(
        &self,
        bound: [Option<Component>; TARGETS],
    ) -> [Component; TARGETS] {
        std::array::from_fn(|index| {
            let written = self.outputs[index];
            let bound = bound[index].filter(|_| written.is_some());
            bound.or(written).unwrap_or_default()
        })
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

fn outputs_of(stage: Stage, interface: &Interface) -> [Option<Component>; TARGETS] {
    let mut outputs = [None; TARGETS];
    if stage == Stage::Pixel {
        for element in &interface.outputs {
            if let Some(output) = outputs.get_mut(element.register as usize) {
                *output = Some(element.component);
            }
        }
    }
    outputs
}

fn next_number() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}
