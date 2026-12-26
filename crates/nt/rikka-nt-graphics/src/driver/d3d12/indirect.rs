use ash::vk;
use rikka_nt_kernel::subsystem::{Argument as _, User};

use super::device::Owner;
use super::list::{EVERYTHING, Recording};
use super::root::{RootSignature, push_range};
use crate::driver::result;
use crate::driver::slot::Slot;
use crate::gpu::generated::{Sequence, Stored, Token};
use crate::gpu::{Device, Error};
use crate::kmt::structures;

structures! {
    CreateSignature {
        stride: u32,
        count: u32,
        arguments: u64,
        root: u64,
        mask: u32,
        end: u32,
    }
    IndirectArgument {
        kind: u32,
        words: [u32; 3],
    }
}

mod kind {
    pub(super) const DRAW: u32 = 0;
    pub(super) const DRAW_INDEXED: u32 = 1;
    pub(super) const DISPATCH: u32 = 2;
    pub(super) const DISPATCH_RAYS: u32 = 9;
    pub(super) const DISPATCH_MESHES: u32 = 10;
    pub(super) const VERTEX_BUFFER: u32 = 3;
    pub(super) const INDEX_BUFFER: u32 = 4;
    pub(super) const CONSTANTS: u32 = 5;
    pub(super) const FIRST_VIEW: u32 = 6;
    pub(super) const LAST_VIEW: u32 = 8;
    pub(super) const INCREMENTING: u32 = 11;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Work {
    Draw,
    DrawIndexed,
    DrawMeshes,
    Dispatch,
    TraceRays,
}

impl Work {
    fn point(self) -> vk::PipelineBindPoint {
        match self {
            Self::Draw | Self::DrawIndexed | Self::DrawMeshes => vk::PipelineBindPoint::GRAPHICS,
            Self::Dispatch => vk::PipelineBindPoint::COMPUTE,
            Self::TraceRays => vk::PipelineBindPoint::RAY_TRACING_KHR,
        }
    }

    fn stages(self) -> vk::ShaderStageFlags {
        match self {
            Self::Draw | Self::DrawIndexed => vk::ShaderStageFlags::ALL_GRAPHICS,
            Self::DrawMeshes => {
                vk::ShaderStageFlags::TASK_EXT
                    | vk::ShaderStageFlags::MESH_EXT
                    | vk::ShaderStageFlags::FRAGMENT
            }
            Self::Dispatch => vk::ShaderStageFlags::COMPUTE,
            Self::TraceRays => vk::ShaderStageFlags::empty(),
        }
    }
}

#[derive(Debug)]
pub(super) struct CommandSignature {
    work: Work,
    stride: u32,
    work_at: u32,
    changes_state: bool,
    sequence: Option<Sequence>,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Placed {
    pub(super) buffer: vk::Buffer,
    pub(super) offset: u64,
    pub(super) address: u64,
}

const WORD_LEN: u32 = size_of::<u32>() as u32;

fn words(at: u32, count: u32) -> vk::PushConstantRange {
    vk::PushConstantRange {
        offset: at * WORD_LEN,
        size: count * WORD_LEN,
        ..push_range()
    }
}

impl CommandSignature {
    fn new(device: &Device, asked: &CreateSignature) -> Result<Self, Error> {
        const ADDRESS_WORDS: u32 = 2;
        let root = Slot::<RootSignature>::from_raw(asked.root).get();
        let argument = |parameter: u32| {
            root.and_then(|root| root.arguments.get(parameter as usize))
                .map_or(0, |argument| argument.at)
        };
        let mut tokens = Vec::new();
        let mut at = 0;
        let mut work = (Work::Draw, 0);
        for index in 0..asked.count as usize {
            let IndirectArgument { kind, words: given } =
                User::new(asked.arguments).at(index).read()?;
            let (token, len) = match kind {
                kind::DRAW => (Token::Draw, 4 * WORD_LEN),
                kind::DRAW_INDEXED => (Token::DrawIndexed, 5 * WORD_LEN),
                kind::DISPATCH => (Token::Dispatch, 3 * WORD_LEN),
                kind::DISPATCH_MESHES => (Token::DrawMeshes, 3 * WORD_LEN),
                kind::DISPATCH_RAYS if index == 0 => {
                    return Ok(Self {
                        work: Work::TraceRays,
                        stride: asked.stride,
                        work_at: 0,
                        changes_state: false,
                        sequence: None,
                    });
                }
                kind::VERTEX_BUFFER => (Token::VertexBuffer(given[0]), 4 * WORD_LEN),
                kind::INDEX_BUFFER => (Token::IndexBuffer, 4 * WORD_LEN),
                kind::CONSTANTS => {
                    let range = words(argument(given[0]) + given[1], given[2]);
                    (Token::PushConstants(range), given[2] * WORD_LEN)
                }
                kind::FIRST_VIEW..=kind::LAST_VIEW => {
                    let range = words(argument(given[0]), ADDRESS_WORDS);
                    (Token::PushConstants(range), ADDRESS_WORDS * WORD_LEN)
                }
                kind::INCREMENTING => {
                    let range = words(argument(given[0]) + given[1], 1);
                    (Token::SequenceIndex(range), 0)
                }
                kind => {
                    tracing::warn!(kind, "unknown indirect argument");
                    return Err(Error::Call(vk::Result::ERROR_FEATURE_NOT_PRESENT));
                }
            };
            match kind {
                kind::DRAW => work = (Work::Draw, at),
                kind::DRAW_INDEXED => work = (Work::DrawIndexed, at),
                kind::DISPATCH => work = (Work::Dispatch, at),
                kind::DISPATCH_MESHES => work = (Work::DrawMeshes, at),
                _ => {}
            }
            tokens.push((token, at));
            at += len;
        }
        let (work, work_at) = work;
        let changes_state = tokens.len() > 1;
        let sequence = match &device.generated {
            Some(generated) if changes_state || work == Work::Dispatch => {
                let stages = work.stages();
                let layout = root.map_or(vk::PipelineLayout::null(), |root| root.layout);
                Some(generated.sequence(stages, asked.stride, layout, &tokens)?)
            }
            _ => None,
        };
        Ok(Self {
            work,
            stride: asked.stride,
            work_at,
            changes_state,
            sequence,
        })
    }

    pub(super) fn run(
        &'static self,
        recording: &mut Recording,
        most: u32,
        arguments: Placed,
        count: Option<Placed>,
    ) -> Result<(), Error> {
        let at = arguments.offset + u64::from(self.work_at);
        let (buffer, stride) = (arguments.buffer, self.stride);
        let needs_sequence = self.changes_state || self.work == Work::Dispatch && count.is_some();
        if needs_sequence {
            let Some(sequence) = &self.sequence else {
                tracing::warn!("processor cannot read commands from memory");
                return Ok(());
            };
            let stored = Stored {
                address: arguments.address,
                len: u64::from(stride) * u64::from(most),
                most,
                count_address: count.map_or(0, |count| count.address),
            };
            return recording.run_sequence(sequence, &stored, self.work.point());
        }
        match (self.work, count) {
            (Work::Dispatch, _) => {
                for index in 0..most {
                    let at = at + u64::from(index) * u64::from(stride);
                    recording.dispatch(|raw, commands| unsafe {
                        raw.cmd_dispatch_indirect(commands, buffer, at);
                    });
                }
            }
            (Work::TraceRays, count) => {
                const RAYS_LEN: u32 = 104;
                let mut from = (arguments.address, stride);
                if let Some(count) = count {
                    let len = u64::from(most) * u64::from(RAYS_LEN);
                    let device = recording.device;
                    let counted = recording.pool.own_scratch(device, len)?;
                    recording.stop_drawing();
                    device.count_rays(
                        recording.commands,
                        count.address,
                        from,
                        counted.address,
                        most,
                    );
                    recording.restore_compute();
                    recording.barrier(EVERYTHING);
                    from = (counted.address, RAYS_LEN);
                }
                for index in 0..most {
                    let address = from.0 + u64::from(index) * u64::from(from.1);
                    recording.trace(|rays, commands| unsafe {
                        rays.indirect.cmd_trace_rays_indirect2(commands, address);
                    });
                }
            }
            (Work::DrawMeshes, count) => {
                let Some(meshes) = &recording.device.meshes else {
                    return Ok(());
                };
                recording.draw(|_, commands| unsafe {
                    match count {
                        None => {
                            meshes.cmd_draw_mesh_tasks_indirect(commands, buffer, at, most, stride);
                        }
                        Some(count) => meshes.cmd_draw_mesh_tasks_indirect_count(
                            commands,
                            buffer,
                            at,
                            count.buffer,
                            count.offset,
                            most,
                            stride,
                        ),
                    }
                });
            }
            (Work::Draw, None) => recording.draw(|raw, commands| unsafe {
                raw.cmd_draw_indirect(commands, buffer, at, most, stride);
            }),
            (Work::DrawIndexed, None) => recording.draw(|raw, commands| unsafe {
                raw.cmd_draw_indexed_indirect(commands, buffer, at, most, stride);
            }),
            (Work::Draw, Some(count)) => recording.draw(|raw, commands| unsafe {
                let (from, offset) = (count.buffer, count.offset);
                raw.cmd_draw_indirect_count(commands, buffer, at, from, offset, most, stride);
            }),
            (Work::DrawIndexed, Some(count)) => recording.draw(|raw, commands| unsafe {
                let (from, offset) = (count.buffer, count.offset);
                raw.cmd_draw_indexed_indirect_count(
                    commands, buffer, at, from, offset, most, stride,
                );
            }),
        }
        Ok(())
    }
}

pub(super) fn create(
    owner: Owner,
    request: User<CreateSignature>,
    slot: Slot<CommandSignature>,
) -> u32 {
    let made = || -> Result<(), Error> {
        let device = owner.get().ok_or(Error::NoGpu)?.gpu;
        let signature = CommandSignature::new(device, &request.read()?)?;
        Ok(slot.put(Some(Box::new(signature)))?)
    };
    result::made(made())
}

pub(super) fn destroy(owner: Owner, slot: Slot<CommandSignature>) {
    if let (Some(state), Some(signature)) = (owner.get(), slot.take())
        && let (Some(generated), Some(sequence)) = (&state.gpu.generated, signature.sequence)
    {
        generated.destroy(sequence);
    }
}
