use rikka_vulkan::vk;

use super::Error;

pub(crate) const EXTENSION: vk::Extension = vk::Extension::ExtDeviceGeneratedCommands;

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

#[derive(Clone, Copy)]
enum TokenData {
    Push(vk::IndirectCommandsPushConstantTokenEXT),
    Vertices(vk::IndirectCommandsVertexBufferTokenEXT),
    Indices(vk::IndirectCommandsIndexBufferTokenEXT),
    Nothing,
}

impl Token {
    fn data(self) -> TokenData {
        match self {
            Self::PushConstants(range) | Self::SequenceIndex(range) => TokenData::Push(
                vk::IndirectCommandsPushConstantTokenEXT::default().update_range(range),
            ),
            Self::VertexBuffer(slot) => TokenData::Vertices(
                vk::IndirectCommandsVertexBufferTokenEXT::default().vertex_binding_unit(slot),
            ),
            Self::IndexBuffer => TokenData::Indices(
                vk::IndirectCommandsIndexBufferTokenEXT::default()
                    .mode(vk::IndirectCommandsInputModeFlagsEXT::DXGI_INDEX_BUFFER),
            ),
            Self::DrawIndexed | Self::Draw | Self::Dispatch | Self::DrawMeshes => {
                TokenData::Nothing
            }
        }
    }

    fn kind(self) -> vk::IndirectCommandsTokenTypeEXT {
        use vk::IndirectCommandsTokenTypeEXT as Kind;
        match self {
            Self::PushConstants(_) => Kind::PUSH_DATA,
            Self::SequenceIndex(_) => Kind::PUSH_DATA_SEQUENCE_INDEX,
            Self::IndexBuffer => Kind::INDEX_BUFFER,
            Self::VertexBuffer(_) => Kind::VERTEX_BUFFER,
            Self::DrawIndexed => Kind::DRAW_INDEXED,
            Self::Draw => Kind::DRAW,
            Self::Dispatch => Kind::DISPATCH,
            Self::DrawMeshes => Kind::DRAW_MESH_TASKS,
        }
    }
}

pub(crate) struct Generated {
    device: rikka_vulkan::Device,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Sequence {
    raw: [vk::IndirectCommandsLayoutEXT; 2],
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
    pub(crate) fn new(device: &rikka_vulkan::Device) -> Self {
        Self {
            device: device.clone(),
        }
    }

    pub(crate) fn sequence(
        &self,
        stages: vk::ShaderStageFlags,
        stride: u32,
        tokens: &[(Token, u32)],
    ) -> Result<Sequence, Error> {
        use vk::IndirectCommandsLayoutUsageFlagsEXT as Usage;
        const USAGES: [Usage; 2] = [Usage::empty(), Usage::EXPLICIT_PREPROCESS];
        let data: Vec<TokenData> = tokens.iter().map(|(token, _)| token.data()).collect();
        let described: Vec<_> = tokens
            .iter()
            .zip(&data)
            .map(|((token, offset), data)| {
                let data = match data {
                    TokenData::Push(push) => vk::IndirectCommandsTokenDataEXT {
                        p_push_constant: push,
                    },
                    TokenData::Vertices(vertices) => vk::IndirectCommandsTokenDataEXT {
                        p_vertex_buffer: vertices,
                    },
                    TokenData::Indices(indices) => vk::IndirectCommandsTokenDataEXT {
                        p_index_buffer: indices,
                    },
                    TokenData::Nothing => vk::IndirectCommandsTokenDataEXT::default(),
                };
                vk::IndirectCommandsLayoutTokenEXT::default()
                    .ty(token.kind())
                    .data(data)
                    .offset(*offset)
            })
            .collect();
        let mut raw = [vk::IndirectCommandsLayoutEXT::null(); USAGES.len()];
        for (usage, raw) in USAGES.into_iter().zip(&mut raw) {
            let information = vk::IndirectCommandsLayoutCreateInfoEXT::default()
                .flags(usage)
                .shader_stages(stages)
                .indirect_stride(stride)
                .tokens(&described);
            *raw = unsafe { self.device.create_indirect_commands_layout(&information)? };
        }
        Ok(Sequence { raw, stages })
    }

    pub(crate) fn destroy(&self, sequence: Sequence) {
        for raw in sequence.raw {
            unsafe { self.device.destroy_indirect_commands_layout(raw) };
        }
    }

    pub(crate) fn scratch_len(
        &self,
        sequence: &Sequence,
        pipeline: vk::Pipeline,
        most: u32,
        is_ahead: bool,
    ) -> u64 {
        let mut with = vk::GeneratedCommandsPipelineInfoEXT::default().pipeline(pipeline);
        let request = vk::GeneratedCommandsMemoryRequirementsInfoEXT::default()
            .indirect_commands_layout(sequence.raw[usize::from(is_ahead)])
            .max_sequence_count(most)
            .max_draw_count(1)
            .push_next(&mut with);
        let mut answer = vk::MemoryRequirements2::default();
        unsafe {
            self.device
                .get_generated_commands_memory_requirements(&request, &mut answer);
        }
        answer.memory_requirements.size
    }

    pub(crate) fn work_out(
        &self,
        commands: vk::CommandBuffer,
        run: &Run,
        state: vk::CommandBuffer,
    ) {
        run.describe(true, |request| unsafe {
            self.device
                .cmd_preprocess_generated_commands(commands, request, state);
        });
    }

    pub(crate) fn execute(&self, commands: vk::CommandBuffer, run: &Run, is_worked_out: bool) {
        run.describe(is_worked_out, |request| unsafe {
            self.device
                .cmd_execute_generated_commands(commands, is_worked_out, request);
        });
    }
}

impl Run {
    fn describe(&self, is_ahead: bool, serve: impl FnOnce(&vk::GeneratedCommandsInfoEXT<'_>)) {
        let Self {
            sequence, stored, ..
        } = self;
        let (scratch, scratch_len) = self.scratch;
        let mut with = vk::GeneratedCommandsPipelineInfoEXT::default().pipeline(self.pipeline);
        let information = vk::GeneratedCommandsInfoEXT::default()
            .shader_stages(sequence.stages)
            .indirect_commands_layout(sequence.raw[usize::from(is_ahead)])
            .indirect_address(stored.address)
            .indirect_address_size(stored.len)
            .preprocess_address(scratch)
            .preprocess_size(scratch_len)
            .max_sequence_count(stored.most)
            .sequence_count_address(stored.count_address)
            .max_draw_count(1)
            .push_next(&mut with);
        serve(&information);
    }
}
