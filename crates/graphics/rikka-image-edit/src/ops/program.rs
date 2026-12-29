use std::sync::Arc;

use bytemuck::{Pod, Zeroable};

use crate::error::Result;
use crate::ops::Effect;
use crate::ops::matte::nearest_clear;
use crate::picture::Frame;
use crate::plane::PlaneRef;
use crate::work::{Io, PushHeader, Work};

const COST: f64 = 1500.0;

/// Push constants every program is compiled against; `rikka-pixel-shader` writes the other side.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ProgramPush {
    head: PushHeader,
    edges: PlaneRef,
    knobs: u64,
    scale: f32,
    time: f32,
    seed: u32,
    pad: u32,
}

/// Compute code compiled while the program runs, and what it needs to be given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProgramCode {
    spirv: Vec<u8>,
    reads_edges: bool,
}

impl ProgramCode {
    /// Takes SPIR-V whose one entry point follows the layout of `ProgramPush`. `reads_edges`
    /// tells that it asks how far a pixel lies inside the shape of its layer.
    #[must_use]
    pub fn new(spirv: Vec<u8>, reads_edges: bool) -> ProgramCode {
        ProgramCode { spirv, reads_edges }
    }

    pub(crate) fn spirv(&self) -> &[u8] {
        &self.spirv
    }
}

/// Runs a program over every pixel.
#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    code: Arc<ProgramCode>,
    knobs: Arc<[f32]>,
    output: u32,
    seed: u32,
    time: f32,
    scale: f32,
    place: Option<Place>,
}

/// Where in its picture the program finds what it paints, in full-size pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Place {
    origin: [f32; 2],
    size: [f32; 2],
}

impl Program {
    #[must_use]
    pub fn new(code: Arc<ProgramCode>) -> Program {
        Program {
            code,
            knobs: Arc::default(),
            output: 0,
            seed: 0,
            time: 0.0,
            scale: 1.0,
            place: None,
        }
    }

    #[must_use]
    pub fn knobs(mut self, knobs: impl Into<Arc<[f32]>>) -> Program {
        self.knobs = knobs.into();
        self
    }

    /// Which of the program's pictures it draws, when it knows several.
    #[must_use]
    pub fn output(mut self, output: u32) -> Program {
        self.output = output;
        self
    }

    #[must_use]
    pub fn seed(mut self, seed: u32) -> Program {
        self.seed = seed;
        self
    }

    /// Seconds since the program began.
    #[must_use]
    pub fn time(mut self, seconds: f32) -> Program {
        self.time = seconds;
        self
    }

    /// Counts positions from `origin` over `size`, both in full-size pixels, for a picture that
    /// has room around what is painted. The whole picture counts otherwise.
    #[must_use]
    pub fn within(mut self, origin: [f32; 2], size: [f32; 2]) -> Program {
        self.place = Some(Place { origin, size });
        self
    }
}

impl Effect for Program {
    fn apply(&self, work: &mut Work, frame: &Frame) -> Result<Frame> {
        let kernel = work.imaging().program(&self.code)?;
        let edges = match self.code.reads_edges {
            true => nearest_clear(work, &frame.plane)?,
            false => frame.plane.clone(),
        };
        let place = self.place.unwrap_or_else(|| Place {
            origin: [0.0; 2],
            size: frame.extent().map(|side| side as f32 / self.scale),
        });
        let given: Vec<f32> = [place.origin, place.size]
            .into_iter()
            .flatten()
            .chain(self.knobs.iter().copied())
            .collect();
        let knobs = work.constants(&given)?;
        let out = work.plane(frame.extent(), frame.depth.working())?;
        let push = ProgramPush {
            head: PushHeader::new(&frame.plane, &out)
                .mode(self.output)
                .clamped(frame.depth.clamps()),
            edges: edges.reference(),
            knobs: knobs.address(),
            scale: self.scale,
            time: self.time,
            seed: self.seed,
            pad: 0,
        };
        let io = Io::new(&frame.plane, &out).read(&edges).read_buffer(&knobs);
        let [width, height] = out.extent();
        work.kernel_at(&kernel, push, io, [0, 0, width, height], COST)?;
        Ok(frame.with_plane(out))
    }

    fn scaled(&self, factor: f32) -> Program {
        Program {
            scale: self.scale * factor,
            ..self.clone()
        }
    }
}

crate::work::push_header!(ProgramPush);
