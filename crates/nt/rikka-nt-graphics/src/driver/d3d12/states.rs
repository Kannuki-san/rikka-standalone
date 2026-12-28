use ash::vk::{AccessFlags2 as A, MemoryBarrier2, PipelineStageFlags2 as S};

use crate::gpu::Abilities;
use crate::kmt::structures;

structures! {
    Barrier {
        kind: u32,
        padding: u32,
        sync_before: u32,
        sync_after: u32,
        access_before: u32,
        access_after: u32,
        rest: [u32; 12],
    }
}

const _: () = assert!(size_of::<Barrier>() == 72);

const ALL: A = A::from_raw(A::MEMORY_READ.as_raw() | A::MEMORY_WRITE.as_raw());
const EVERYTHING: (S, A) = (S::ALL_COMMANDS, ALL);
const WRITES: A = A::from_raw(
    A::SHADER_WRITE.as_raw()
        | A::COLOR_ATTACHMENT_WRITE.as_raw()
        | A::DEPTH_STENCIL_ATTACHMENT_WRITE.as_raw()
        | A::TRANSFER_WRITE.as_raw()
        | A::ACCELERATION_STRUCTURE_WRITE_KHR.as_raw()
        | A::MEMORY_WRITE.as_raw(),
);
const RATE_STAGE: S = S::FRAGMENT_SHADING_RATE_ATTACHMENT_KHR;
const RATE_ACCESS: A = A::FRAGMENT_SHADING_RATE_ATTACHMENT_READ_KHR;
const RAY_STAGES: S = S::from_raw(
    S::RAY_TRACING_SHADER_KHR.as_raw()
        | S::ACCELERATION_STRUCTURE_BUILD_KHR.as_raw()
        | S::ACCELERATION_STRUCTURE_COPY_KHR.as_raw(),
);
const RAY_ACCESSES: A = A::from_raw(
    A::ACCELERATION_STRUCTURE_READ_KHR.as_raw() | A::ACCELERATION_STRUCTURE_WRITE_KHR.as_raw(),
);

struct Meanings {
    known: u32,
    of: [u64; u32::BITS as usize],
}

impl Meanings {
    const fn new(pairs: &[(u32, u64)]) -> Self {
        let mut made = Self {
            known: 0,
            of: [0; u32::BITS as usize],
        };
        let mut index = 0;
        while index < pairs.len() {
            let (bit, meaning) = pairs[index];
            made.known |= bit;
            made.of[bit.trailing_zeros() as usize] = meaning;
            index += 1;
        }
        made
    }

    fn all(&self, mut bits: u32) -> Option<u64> {
        if bits & !self.known != 0 {
            return None;
        }
        let mut meaning = 0;
        while bits != 0 {
            meaning |= self.of[bits.trailing_zeros() as usize];
            bits &= bits - 1;
        }
        Some(meaning)
    }
}

mod sync {
    use super::{Meanings, S};

    pub(super) const CLEARS: u32 = 0x8000;
    pub(super) const MEASURES: u32 = 0x4000;
    pub(super) const SPLIT: u32 = 0x8000_0000;

    const VERTEX_SHADING: u64 =
        S::VERTEX_ATTRIBUTE_INPUT.as_raw() | S::PRE_RASTERIZATION_SHADERS.as_raw();
    const COMPUTE: u64 = S::COMPUTE_SHADER.as_raw();
    const PIXELS: u64 = S::FRAGMENT_SHADER.as_raw();
    const TRANSFER: u64 = S::ALL_TRANSFER.as_raw();
    const RAYS: u64 = S::RAY_TRACING_SHADER_KHR.as_raw();
    const BUILDS: u64 = S::ACCELERATION_STRUCTURE_BUILD_KHR.as_raw();
    const COPIES: u64 = S::ACCELERATION_STRUCTURE_COPY_KHR.as_raw();

    pub(super) static STAGES: Meanings = Meanings::new(&[
        (0x1, S::ALL_COMMANDS.as_raw()),
        (0x2, S::ALL_GRAPHICS.as_raw()),
        (0x4, S::VERTEX_INPUT.as_raw()),
        (0x8, VERTEX_SHADING),
        (0x10, PIXELS),
        (
            0x20,
            S::EARLY_FRAGMENT_TESTS.as_raw() | S::LATE_FRAGMENT_TESTS.as_raw(),
        ),
        (0x40, S::COLOR_ATTACHMENT_OUTPUT.as_raw()),
        (0x80, COMPUTE),
        (0x100, RAYS),
        (0x200, TRANSFER),
        (0x400, TRANSFER),
        (
            0x800,
            S::DRAW_INDIRECT.as_raw()
                | S::COMMAND_PREPROCESS_NV.as_raw()
                | S::CONDITIONAL_RENDERING_EXT.as_raw(),
        ),
        (0x1000, VERTEX_SHADING | COMPUTE | PIXELS | RAYS),
        (0x2000, VERTEX_SHADING | COMPUTE | RAYS),
        (MEASURES, BUILDS | COPIES | TRANSFER),
        (CLEARS, COMPUTE | TRANSFER),
        (0x80_0000, BUILDS),
        (0x100_0000, BUILDS | COPIES),
    ]);
}

mod access {
    use super::{A, ALL, Meanings};

    pub(super) const COMMON: u32 = 0;
    pub(super) const UNORDERED: u32 = 0x10;
    pub(super) const STREAMS: u32 = 0x100;
    pub(super) const RATES: u32 = 0x1_0000;
    pub(super) static ACCESSES: Meanings = Meanings::new(&[
        (0x1, A::VERTEX_ATTRIBUTE_READ.as_raw()),
        (0x2, A::UNIFORM_READ.as_raw()),
        (0x4, A::INDEX_READ.as_raw()),
        (
            0x8,
            A::COLOR_ATTACHMENT_READ.as_raw() | A::COLOR_ATTACHMENT_WRITE.as_raw(),
        ),
        (
            UNORDERED,
            A::SHADER_READ.as_raw() | A::SHADER_WRITE.as_raw() | super::RAY_ACCESSES.as_raw(),
        ),
        (
            0x20,
            A::DEPTH_STENCIL_ATTACHMENT_READ.as_raw() | A::DEPTH_STENCIL_ATTACHMENT_WRITE.as_raw(),
        ),
        (0x40, A::DEPTH_STENCIL_ATTACHMENT_READ.as_raw()),
        (0x80, A::SHADER_READ.as_raw()),
        (STREAMS, ALL.as_raw()),
        (
            0x200,
            A::INDIRECT_COMMAND_READ.as_raw()
                | A::COMMAND_PREPROCESS_READ_NV.as_raw()
                | A::CONDITIONAL_RENDERING_READ_EXT.as_raw(),
        ),
        (0x400, A::TRANSFER_WRITE.as_raw()),
        (0x800, A::TRANSFER_READ.as_raw()),
        (0x1000, A::TRANSFER_WRITE.as_raw()),
        (0x2000, A::TRANSFER_READ.as_raw()),
        (0x4000, A::ACCELERATION_STRUCTURE_READ_KHR.as_raw()),
        (0x8000, super::RAY_ACCESSES.as_raw()),
        (RATES, super::RATE_ACCESS.as_raw()),
        (0x8000_0000, 0),
    ]);
}

pub(super) fn shows_arguments(barrier: &MemoryBarrier2<'_>) -> bool {
    let shown = barrier.dst_access_mask;
    barrier.src_access_mask.intersects(WRITES)
        && shown.intersects(A::INDIRECT_COMMAND_READ | A::MEMORY_READ)
}

fn add(merged: &mut MemoryBarrier2<'_>, before: (S, A), after: (S, A)) {
    merged.src_stage_mask |= before.0;
    merged.src_access_mask |= before.1 & WRITES;
    merged.dst_stage_mask |= after.0;
    merged.dst_access_mask |= after.1;
}

fn side(sync: u32, access: u32) -> (S, A) {
    let stages = sync::STAGES.all(sync).map_or(S::ALL_COMMANDS, S::from_raw);
    if stages.is_empty() {
        return (stages, A::empty());
    }
    let accesses = access::ACCESSES
        .all(access)
        .filter(|_| access != access::COMMON)
        .map_or(ALL, A::from_raw);
    if access & access::RATES != 0 {
        (stages | RATE_STAGE, accesses)
    } else if access & access::STREAMS != 0 {
        (S::ALL_COMMANDS, accesses)
    } else if sync & (sync::CLEARS | sync::MEASURES) != 0 && access & access::UNORDERED != 0 {
        (stages, accesses | A::TRANSFER_WRITE)
    } else {
        (stages, accesses)
    }
}

pub(super) fn add_barrier(
    merged: &mut MemoryBarrier2<'_>,
    barrier: &Barrier,
    abilities: &Abilities,
) {
    const RANGED: u32 = 3;
    if barrier.kind == RANGED {
        add(merged, EVERYTHING, EVERYTHING);
    } else if barrier.sync_after != sync::SPLIT {
        let before = if barrier.sync_before == sync::SPLIT {
            EVERYTHING
        } else {
            side(barrier.sync_before, barrier.access_before)
        };
        add(
            merged,
            before,
            side(barrier.sync_after, barrier.access_after),
        );
    }
    let unknown = [
        (abilities.has_rays, RAY_STAGES, RAY_ACCESSES),
        (abilities.has_shading_rates, RATE_STAGE, RATE_ACCESS),
    ];
    for (_, stages, accesses) in unknown.into_iter().filter(|(is_known, ..)| !is_known) {
        merged.src_stage_mask &= !stages;
        merged.dst_stage_mask &= !stages;
        merged.src_access_mask &= !accesses;
        merged.dst_access_mask &= !accesses;
    }
}
