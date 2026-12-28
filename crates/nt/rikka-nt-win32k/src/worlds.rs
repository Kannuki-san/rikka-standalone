use std::sync::atomic::{AtomicU32, Ordering};

use rikka_nt_abi::{NtStatus, Plain};
use rikka_nt_kernel::subsystem::{SharedMemory, preferences};

use crate::geometry::Rect;
use crate::metrics::Dots;

const USUAL_DOTS: u16 = 96;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum World {
    #[default]
    Usual,
    Exact,
}

mod context {
    pub(super) const AWARENESS: u32 = 0xf;
    pub(super) const IS_VALID: u32 = 0x10;
    pub(super) const DOTS_SHIFT: u32 = 8;
    pub(super) const UNAWARE: u32 = 0;
    pub(super) const OF_SYSTEM: u32 = 1;
}

static CONTEXT: AtomicU32 = AtomicU32::new(0);

impl World {
    pub(crate) const ALL: [Self; 2] = [Self::Usual, Self::Exact];

    pub(crate) fn current() -> Self {
        Self::of_context(CONTEXT.load(Ordering::Relaxed))
    }

    pub(crate) fn of_context(context: u32) -> Self {
        if context & context::AWARENESS == context::UNAWARE {
            Self::Usual
        } else {
            Self::Exact
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Fineness(pub(crate) f64);

impl Default for Fineness {
    fn default() -> Self {
        Self(1.0)
    }
}

impl Fineness {
    pub(crate) fn between(units: i32, pixels: i32) -> Self {
        const STEPS: f64 = 120.0;
        let steps = f64::from(pixels) / f64::from(units) * STEPS;
        Self((steps.round() / STEPS).max(1.0))
    }

    pub(crate) fn dots(self, world: World) -> Dots {
        Dots(match world {
            World::Usual => USUAL_DOTS,
            World::Exact => {
                let scale = preferences().scale.unwrap_or(self.0);
                (f64::from(USUAL_DOTS) * scale).round() as u16
            }
        })
    }

    pub(crate) fn grain(self, world: World) -> f64 {
        match world {
            World::Usual => 1.0,
            World::Exact => 1.0 / self.0,
        }
    }

    fn carried(self, length: i32, from: World, to: World) -> i32 {
        (f64::from(length) * self.grain(from) / self.grain(to)).round() as i32
    }

    pub(crate) fn rect(self, rect: Rect, from: World, to: World) -> Rect {
        if from == to {
            return rect;
        }
        let side = |length| self.carried(length, from, to);
        Rect {
            left: side(rect.left),
            top: side(rect.top),
            right: side(rect.right),
            bottom: side(rect.bottom),
        }
    }
}

pub(crate) fn context_of_process(fineness: Fineness) -> u32 {
    match CONTEXT.load(Ordering::Relaxed) {
        0 => u32::from(USUAL_DOTS) << context::DOTS_SHIFT | context::IS_VALID | context::UNAWARE,
        context if context & context::AWARENESS == context::OF_SYSTEM => {
            u32::from(fineness.dots(World::Exact).0) << context::DOTS_SHIFT
                | context & (context::IS_VALID | context::AWARENESS)
        }
        context => context,
    }
}

#[derive(Debug)]
pub(crate) struct Worlds([SharedMemory; 2]);

impl Worlds {
    pub(crate) fn new(len: usize) -> Result<Self, NtStatus> {
        Ok(Self([SharedMemory::new(len)?, SharedMemory::new(len)?]))
    }

    pub(crate) fn of(&self, world: World) -> &SharedMemory {
        &self.0[world as usize]
    }

    pub(crate) fn address(&self) -> u64 {
        self.of(World::current()).address()
    }

    pub(crate) fn get<T: Plain>(&self, offset: usize) -> T {
        self.of(World::Usual).get(offset)
    }

    pub(crate) fn put<T: Plain>(&self, offset: usize, value: T) {
        for memory in &self.0 {
            memory.put(offset, value);
        }
    }

    pub(crate) fn clear(&self, offset: usize, len: usize) {
        for memory in &self.0 {
            memory.clear(offset, len);
        }
    }

    pub(crate) fn words<const COUNT: usize>(&self, offset: usize) -> [&[AtomicU32; COUNT]; 2] {
        self.0.each_ref().map(|memory| memory.words(offset))
    }

    fn change(&self, from: World, to: World) -> Result<(), NtStatus> {
        self.of(to).take_place_of(self.of(from))
    }
}

pub(crate) fn enter(context: u32, memories: [&Worlds; 2]) -> Result<(), NtStatus> {
    let from = World::current();
    let to = World::of_context(context);
    if from != to {
        for memory in memories {
            memory.change(from, to)?;
        }
    }
    CONTEXT.store(context, Ordering::Relaxed);
    Ok(())
}
