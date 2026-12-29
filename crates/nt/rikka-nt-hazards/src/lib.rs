//! Finds the barriers that commands for the graphics processor need, for an
//! interface such as Direct3D 11 whose programs never name any.
//!
//! Barriers that reach phases nobody waits in are what makes them expensive:
//! on NVIDIA one that reaches [`Phase::Arguments`] stops the processor until it
//! is idle, and one that reaches [`Phase::Constants`] empties caches all
//! shaders use. So a barrier here reaches only the phases that are about to
//! touch what an earlier command wrote.

use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering::Relaxed;

use rikka_vulkan::vk::{self, AccessFlags2 as A, PipelineStageFlags2 as S};

/// Where commands touch resources, of which each has caches of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Phase {
    /// Arguments of draws and conditions, read before anything else runs.
    Arguments,
    /// Indices and vertices.
    Inputs,
    /// Uniform buffers in shaders of any stage.
    Constants,
    /// Shaders before rasterization.
    Shapes,
    Pixels,
    Kernels,
    Colors,
    Depths,
    /// Transform feedback.
    Streams,
    Transfers,
}

const PHASES: [Phase; 10] = [
    Phase::Arguments,
    Phase::Inputs,
    Phase::Constants,
    Phase::Shapes,
    Phase::Pixels,
    Phase::Kernels,
    Phase::Colors,
    Phase::Depths,
    Phase::Streams,
    Phase::Transfers,
];

struct Scope {
    stages: S,
    reads: A,
    writes: A,
}

impl Phase {
    fn scope(self) -> Scope {
        let (stages, reads, writes) = match self {
            Self::Arguments => (
                S::DRAW_INDIRECT | S::CONDITIONAL_RENDERING_EXT,
                A::INDIRECT_COMMAND_READ
                    | A::CONDITIONAL_RENDERING_READ_EXT
                    | A::TRANSFORM_FEEDBACK_COUNTER_READ_EXT,
                A::empty(),
            ),
            Self::Inputs => (
                S::VERTEX_INPUT,
                A::INDEX_READ | A::VERTEX_ATTRIBUTE_READ,
                A::empty(),
            ),
            Self::Constants => (
                S::PRE_RASTERIZATION_SHADERS | S::FRAGMENT_SHADER | S::COMPUTE_SHADER,
                A::UNIFORM_READ,
                A::empty(),
            ),
            Self::Shapes => (
                S::PRE_RASTERIZATION_SHADERS,
                A::SHADER_READ,
                A::SHADER_WRITE,
            ),
            Self::Pixels => (S::FRAGMENT_SHADER, A::SHADER_READ, A::SHADER_WRITE),
            Self::Kernels => (S::COMPUTE_SHADER, A::SHADER_READ, A::SHADER_WRITE),
            Self::Colors => (
                S::COLOR_ATTACHMENT_OUTPUT,
                A::COLOR_ATTACHMENT_READ,
                A::COLOR_ATTACHMENT_WRITE,
            ),
            Self::Depths => (
                S::EARLY_FRAGMENT_TESTS | S::LATE_FRAGMENT_TESTS,
                A::DEPTH_STENCIL_ATTACHMENT_READ,
                A::DEPTH_STENCIL_ATTACHMENT_WRITE,
            ),
            Self::Streams => (
                S::TRANSFORM_FEEDBACK_EXT | S::DRAW_INDIRECT,
                A::TRANSFORM_FEEDBACK_COUNTER_READ_EXT,
                A::TRANSFORM_FEEDBACK_WRITE_EXT | A::TRANSFORM_FEEDBACK_COUNTER_WRITE_EXT,
            ),
            Self::Transfers => (S::ALL_TRANSFER, A::TRANSFER_READ, A::TRANSFER_WRITE),
        };
        Scope {
            stages,
            reads,
            writes,
        }
    }
}

/// Several phases.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Phases(u16);

impl Phases {
    #[must_use]
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    fn iter(self) -> impl Iterator<Item = Phase> {
        { PHASES.into_iter() }.filter(move |phase| self.0 & 1 << *phase as u8 != 0)
    }
}

impl std::ops::BitOrAssign for Phases {
    fn bitor_assign(&mut self, other: Self) {
        self.0 |= other.0;
    }
}

/// When a resource was last written and read, as [`Hazards`] count time.
#[derive(Debug, Default)]
#[repr(align(64))]
pub struct Marks {
    written: AtomicU64,
    read: AtomicU64,
}

/// What a command does with a resource.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Access {
    pub phase: Phase,
    pub writes: bool,
}

impl Access {
    #[must_use]
    pub fn reading(phase: Phase) -> Self {
        Self {
            phase,
            writes: false,
        }
    }

    #[must_use]
    pub fn writing(phase: Phase) -> Self {
        Self {
            phase,
            writes: true,
        }
    }
}

const WRITES_SHIFT: u32 = 16;

/// What the commands recorded so far wrote and which phases can see it.
#[derive(Debug)]
pub struct Hazards {
    epoch: u64,
    seen: [u64; PHASES.len()],
    unseen: [u32; PHASES.len()],
    noted: u32,
}

impl Default for Hazards {
    fn default() -> Self {
        Self {
            epoch: 1,
            seen: [1; PHASES.len()],
            unseen: [0; PHASES.len()],
            noted: 0,
        }
    }
}

impl Hazards {
    /// The phases that have to be [shown](Self::show) what was done before a
    /// command may touch a resource so.
    #[must_use]
    pub fn needed(&self, marks: &Marks, access: Access) -> Phases {
        let written = marks.written.load(Relaxed);
        let last = if access.writes {
            written.max(marks.read.load(Relaxed))
        } else {
            written
        };
        let is_hazard = last >= self.seen[access.phase as usize];
        Phases(u16::from(is_hazard) << access.phase as u8)
    }

    /// Notes that the next command touches a resource so.
    pub fn note(&mut self, marks: &Marks, access: Access) {
        let (marked, mark) = if access.writes {
            (&marks.written, 1 << WRITES_SHIFT)
        } else {
            (&marks.read, 1)
        };
        if marked.load(Relaxed) != self.epoch {
            marked.store(self.epoch, Relaxed);
        }
        let mark = mark << access.phase as u8;
        if self.noted & mark == 0 {
            self.noted |= mark;
            for unseen in &mut self.unseen {
                *unseen |= mark;
            }
        }
    }

    /// The barrier that lets phases see everything recorded before it.
    pub fn show(&mut self, to: Phases) -> vk::MemoryBarrier2<'static> {
        self.epoch += 1;
        self.noted = 0;
        let (mut before, mut barrier) = (0, vk::MemoryBarrier2::default());
        for phase in to.iter() {
            before |= std::mem::take(&mut self.unseen[phase as usize]);
            self.seen[phase as usize] = self.epoch;
            let scope = phase.scope();
            barrier.dst_stage_mask |= scope.stages;
            barrier.dst_access_mask |= scope.reads | scope.writes;
        }
        for phase in PHASES {
            let (read, written) = (before >> phase as u8, before >> phase as u8 >> WRITES_SHIFT);
            let scope = phase.scope();
            if (read | written) & 1 != 0 {
                barrier.src_stage_mask |= scope.stages;
            }
            if written & 1 != 0 {
                barrier.src_access_mask |= scope.writes;
            }
        }
        barrier
    }

    /// The barrier behind which all phases see everything, also what was never
    /// [noted](Self::note).
    pub fn show_everything(&mut self) -> vk::MemoryBarrier2<'static> {
        self.epoch += 1;
        *self = Self {
            epoch: self.epoch,
            seen: [self.epoch; PHASES.len()],
            ..Self::default()
        };
        vk::MemoryBarrier2::default()
            .src_stage_mask(S::ALL_COMMANDS)
            .src_access_mask(A::MEMORY_WRITE)
            .dst_stage_mask(S::ALL_COMMANDS)
            .dst_access_mask(A::MEMORY_READ | A::MEMORY_WRITE)
    }
}
