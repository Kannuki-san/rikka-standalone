use rikka_nt_shader::{Compiled, Stage};
use rikka_nt_shader_cache::ShaderKey;
use rikka_vulkan::vk;

use super::shader::Uses;
use crate::driver::stage_flags;
use crate::gpu::{Code, Device, Error, Mappings, Part, StageCode, bytes_of};

#[derive(Clone, Copy, Debug)]
pub(in crate::driver) enum Program {
    Object(vk::ShaderEXT),
    Library(vk::Pipeline),
    Computation(vk::Pipeline),
    Joined,
}

#[derive(Debug)]
pub(in crate::driver) struct Made {
    pub(in crate::driver) program: Program,
    pub(in crate::driver) uses: Uses,
}

#[derive(Clone, Copy, Debug)]
enum Way {
    Object,
    Library(Part<'static>),
    Computation,
}

impl Way {
    fn of(device: &Device, stage: Stage) -> Option<Self> {
        match stage {
            Stage::Compute => Some(Self::Computation),
            _ if !device.gpu.links_shaders() => Some(Self::Object),
            Stage::Vertex => Some(Self::Library(Part::Shapes)),
            Stage::Pixel => Some(Self::Library(Part::Pixels)),
            _ => None,
        }
    }

    fn make(
        self,
        device: &Device,
        stage: Stage,
        spirv: &[u32],
        mappings: &Mappings,
    ) -> Result<Program, Error> {
        let stages = [StageCode {
            stage: stage_flags(stage),
            words: spirv,
            mappings,
        }];
        let code = Code {
            stages: &stages,
            kept: None,
        };
        Ok(match self {
            Self::Object => {
                let kind = vk::ShaderCodeTypeEXT::SPIRV;
                Program::Object(create_object(
                    device,
                    stage,
                    kind,
                    bytes_of(spirv),
                    mappings,
                )?)
            }
            Self::Library(part) => Program::Library(device.library(part, code)?),
            Self::Computation => Program::Computation(device.computation(code)?),
        })
    }

    fn restore(
        self,
        device: &Device,
        stage: Stage,
        binary: &[u8],
        mappings: &Mappings,
    ) -> Option<Program> {
        let stages = [StageCode {
            stage: stage_flags(stage),
            words: &[],
            mappings,
        }];
        let made = match self {
            Self::Object => {
                let blocks = aligned(binary);
                let bytes = &bytes_of(&blocks)[..binary.len()];
                let kind = vk::ShaderCodeTypeEXT::BINARY;
                create_object(device, stage, kind, bytes, mappings).map(Program::Object)
            }
            Self::Library(part) => {
                return library_from(device, part, &stages, binary).map(Program::Library);
            }
            Self::Computation => {
                let opened = device.binaries.as_ref()?.open(binary)?;
                let code = Code {
                    stages: &stages,
                    kept: Some(&opened),
                };
                device.computation(code).map(Program::Computation)
            }
        };
        usable(made)
    }
}

impl Program {
    fn capture(self, device: &Device) -> Option<Vec<u8>> {
        match self {
            Self::Object(raw) => unsafe { device.raw.get_shader_binary_data(raw) }
                .inspect_err(|error| tracing::warn!("failed to read made shader: {error}"))
                .ok(),
            Self::Library(raw) | Self::Computation(raw) => { device.binaries.as_ref()? }
                .capture(raw)
                .inspect_err(|error| tracing::warn!("failed to read made shader: {error}"))
                .ok(),
            Self::Joined => None,
        }
    }

    fn destroy(self, device: &Device) {
        match self {
            Self::Object(raw) => unsafe { device.raw.destroy_shader(raw) },
            Self::Library(raw) | Self::Computation(raw) => unsafe {
                device.raw.destroy_pipeline(raw);
            },
            Self::Joined => {}
        }
    }
}

impl Made {
    pub(super) fn new(device: &Device, compiled: &Compiled) -> Result<Self, Error> {
        let uses = Uses::new(device, compiled);
        let stage = compiled.stage;
        let Some(way) = Way::of(device, stage) else {
            let program = Program::Joined;
            return Ok(Self { program, uses });
        };
        let key = ShaderKey::of(bytes_of(&compiled.spirv));
        let mappings = uses.mappings(device, stage);
        mark_used(device, key);
        let known = device.restored(key, |binary| way.restore(device, stage, binary, &mappings));
        let program = if let Some(program) = known {
            program
        } else {
            tracing::debug!(?stage, "compiling a shader for a draw");
            let program = way.make(device, stage, &compiled.spirv, &mappings)?;
            keep(device, key, program.capture(device));
            program
        };
        Ok(Self { program, uses })
    }

    pub(super) fn destroy(&self, device: &Device) {
        self.program.destroy(device);
    }
}

#[derive(Debug)]
enum Place {
    Kept,
    Held(Vec<u8>),
}

#[derive(Debug)]
pub(super) struct Packed {
    key: ShaderKey,
    stage: Stage,
    way: Way,
    place: Place,
    uses: Uses,
}

pub(super) enum Prepared {
    Packed(Packed),
    Made(Made),
    Later,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Turn {
    First,
    Second,
}

impl Prepared {
    pub(super) fn new(device: &Device, compiled: &Compiled, turn: Turn) -> Result<Self, Error> {
        let uses = Uses::new(device, compiled);
        let stage = compiled.stage;
        let Some(way) = Way::of(device, stage) else {
            let program = Program::Joined;
            return Ok(Self::Made(Made { program, uses }));
        };
        let key = ShaderKey::of(bytes_of(&compiled.spirv));
        let mappings = uses.mappings(device, stage);
        let kept = device.kept_shaders();
        let is_expected = kept.is_some_and(|kept| kept.was_used(key));
        let place = if kept.is_some_and(|kept| kept.contains(key)) {
            Place::Kept
        } else if turn == Turn::First && !is_expected {
            return Ok(Self::Later);
        } else {
            let program = way.make(device, stage, &compiled.spirv, &mappings)?;
            match keep(device, key, program.capture(device)) {
                Some(place) if !is_expected => {
                    program.destroy(device);
                    place
                }
                _ => return Ok(Self::Made(Made { program, uses })),
            }
        };
        let packed = Packed {
            key,
            stage,
            way,
            place,
            uses,
        };
        let made = is_expected.then(|| packed.unpack(device)).flatten();
        Ok(made.map_or(Self::Packed(packed), Self::Made))
    }
}

impl Packed {
    pub(super) fn unpack_for_draw(&self, device: &Device) -> Option<Made> {
        mark_used(device, self.key);
        self.unpack(device)
    }

    fn unpack(&self, device: &Device) -> Option<Made> {
        let mappings = self.uses.mappings(device, self.stage);
        let restore = |binary: &[u8]| self.way.restore(device, self.stage, binary, &mappings);
        let program = match &self.place {
            Place::Kept => device.restored(self.key, restore),
            Place::Held(binary) => restore(binary),
        };
        Some(Made {
            program: program?,
            uses: self.uses.clone(),
        })
    }
}

fn usable<T>(restored: Result<T, Error>) -> Option<T> {
    restored
        .inspect_err(|error| tracing::debug!("driver refuses kept shader: {error}"))
        .ok()
}

fn library_from(
    device: &Device,
    part: Part<'_>,
    stages: &[StageCode<'_>],
    binary: &[u8],
) -> Option<vk::Pipeline> {
    let opened = device.binaries.as_ref()?.open(binary)?;
    let kept = Some(&opened);
    usable(device.library(part, Code { stages, kept }))
}

fn mark_used(device: &Device, key: ShaderKey) {
    if let Some(kept) = device.kept_shaders() {
        kept.mark_used(key);
    }
}

pub(super) fn joined_library(
    device: &Device,
    stages: &[StageCode<'_>],
) -> Result<vk::Pipeline, Error> {
    let all: Vec<u8> = { stages.iter() }
        .flat_map(|code| bytes_of(code.words))
        .copied()
        .collect();
    let key = ShaderKey::of(&all);
    let restore = |binary: &[u8]| library_from(device, Part::Shapes, stages, binary);
    if let Some(library) = device.restored(key, restore) {
        return Ok(library);
    }
    let code = Code { stages, kept: None };
    let library = device.library(Part::Shapes, code)?;
    keep(device, key, Program::Library(library).capture(device));
    Ok(library)
}

fn keep(device: &Device, key: ShaderKey, binary: Option<Vec<u8>>) -> Option<Place> {
    let binary = binary?;
    let is_kept = device
        .kept_shaders()
        .is_some_and(|kept| kept.keep(key, &binary));
    Some(if is_kept {
        Place::Kept
    } else {
        Place::Held(binary)
    })
}

fn aligned(binary: &[u8]) -> Vec<u128> {
    let blocks = binary.chunks(size_of::<u128>());
    blocks
        .map(|bytes| {
            let mut block = [0; size_of::<u128>()];
            block[..bytes.len()].copy_from_slice(bytes);
            u128::from_ne_bytes(block)
        })
        .collect()
}

fn create_object(
    device: &Device,
    stage: Stage,
    kind: vk::ShaderCodeTypeEXT,
    code: &[u8],
    mappings: &Mappings,
) -> Result<vk::ShaderEXT, Error> {
    let next = match stage {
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
    let mut mappings = mappings.list();
    let information = [vk::ShaderCreateInfoEXT::default()
        .flags(vk::ShaderCreateFlagsEXT::DESCRIPTOR_HEAP)
        .stage(stage_flags(stage))
        .next_stage(next)
        .code_type(kind)
        .code(code)
        .name(c"main")
        .push_next(&mut mappings)];
    let made = unsafe { device.raw.create_shaders(&information) };
    Ok(made.map_err(|(_, error)| error)?[0])
}
