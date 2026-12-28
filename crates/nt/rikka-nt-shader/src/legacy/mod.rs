//! Shaders of Direct3D 9: bytecode of versions 1 to 3. The fixed functions of
//! older cards never get here, as the runtime turns them into bytecode.

mod arithmetic;
mod decode;
mod flow;
mod machine;
mod registers;
mod textures;
mod vertex;

use std::collections::{BTreeMap, BTreeSet};

use crate::emit::Emitter;
use crate::{
    Adaptation, Binding, Compiled, Error, Interface, Processor, Result, Stage, Tessellation,
};

use machine::Machine;

pub use decode::{Code, Semantic, usage};

/// Where the driver puts what the state of the device adds to shaders: rows
/// of four numbers in the second constant buffer of each stage.
pub mod environment {
    /// How far positions move so that pixels lie where they used to.
    pub const SHIFT: u32 = 0;
    /// The value alpha is compared with, and the scale, end and density of fog.
    pub const LIMITS: u32 = 1;
    pub const FOG_COLOR: u32 = 2;
    /// The size of points and its least and greatest value.
    pub const POINT: u32 = 3;
    pub const CLIP_PLANES: u32 = 4;
    /// A row for each stage of textures from here on.
    pub const BUMP_MATRICES: u32 = 10;
    pub const BUMP_LUMINANCE: u32 = 18;
    /// Whole numbers of loops, a row each.
    pub const INTEGERS: u32 = 26;
    /// A bit for each condition.
    pub const CONDITIONS: u32 = 42;
    pub const ROWS: u32 = 43;
}

/// What takes positions on the screen back in front of the viewport: rows of
/// the first constant buffer.
pub mod placement {
    pub const SCALE: u32 = 0;
    pub const OFFSET: u32 = 1;
}

/// How many textures a pixel shader sees; a vertex shader sees four.
pub const SAMPLERS: usize = 16;
pub const STAGES: usize = 8;
pub const CLIP_PLANES: usize = 6;

/// The shape of a bound texture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Shape {
    #[default]
    Plane,
    Cube,
    Space,
}

/// Where fog gets its strength from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Fog {
    #[default]
    None,
    /// The vertices carry it.
    Vertex,
    Linear,
    Exponential,
    Squared,
}

/// What a vertex shader is made for besides its code.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct VertexState {
    /// How many planes cut what is drawn.
    pub clip_planes: u8,
    /// The shapes of the four textures it sees.
    pub shapes: [Shape; 4],
}

/// What a pixel shader is made for besides its code.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PixelState {
    /// How alpha is compared, as `D3DCMPFUNC`; pixels that fail go. Zero for
    /// no test.
    pub alpha_test: u8,
    pub fog: Fog,
    /// Whether the depth fog sees grows with the distance and not with what is
    /// in the depth buffer.
    pub has_eye_fog: bool,
    pub is_flat: bool,
    /// Whether the texture coordinates are those within a point.
    pub is_point: bool,
    /// The vertex outputs there are, a bit for each location.
    pub provided: u32,
    pub shapes: [Shape; SAMPLERS],
    /// Textures that answer a comparison of depths.
    pub shadows: u16,
    /// Stages whose coordinates are divided by their last one.
    pub projected: u8,
}

/// The coordinates of a texture a vertex on the screen has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ScreenCoordinates {
    /// How many there are, or zero for none.
    pub count: u8,
    /// Whether the last one divides the others.
    pub is_projected: bool,
}

/// What vertices have whose positions are those on the screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ScreenVertices {
    pub has_colors: [bool; 2],
    /// Whether they have fog of their own; otherwise the alpha of the second
    /// color is it.
    pub has_fog: bool,
    pub has_point_size: bool,
    pub coordinates: [ScreenCoordinates; STAGES],
}

/// Where the vertices on the screen find what they have.
pub mod inputs {
    pub const POSITION: u32 = 0;
    pub const FOG: u32 = 1;
    pub const POINT_SIZE: u32 = 2;
    pub const COLORS: u32 = 3;
    pub const COORDINATES: u32 = 5;
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum VertexProgram {
    Code(Code),
    Screen(ScreenVertices),
}

/// A shader of Direct3D 9 and all it is made for.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum LegacyShader {
    Vertex(VertexProgram, VertexState),
    Pixel(Code, PixelState),
}

/// The number of the output through which vertices pass something on to
/// pixels.
#[must_use]
pub fn location_of(semantic: Semantic) -> u32 {
    const REST: u32 = 31;
    let Semantic { usage, index } = semantic;
    match (usage, index) {
        (usage::COLOR, 0..=3) => index,
        (usage::COORDINATES, 0..=15) => 4 + index,
        (usage::FOG, 0) => 20,
        (usage::NORMAL, 0..=1) => 21 + index,
        (usage::TANGENT, 0) => 23,
        (usage::BINORMAL, 0) => 24,
        (usage::WEIGHTS, 0) => 25,
        (usage::INDICES, 0) => 26,
        (usage::POSITION, 1..=2) => 26 + index,
        (usage::DEPTH, 0) => 29,
        (usage::SAMPLE, 0) => 30,
        _ => REST,
    }
}

impl LegacyShader {
    #[must_use]
    pub fn stage(&self) -> Stage {
        match self {
            Self::Vertex(..) => Stage::Vertex,
            Self::Pixel(..) => Stage::Pixel,
        }
    }

    /// The bytecode, if it is made of any.
    #[must_use]
    pub fn code(&self) -> Option<&Code> {
        match self {
            Self::Vertex(VertexProgram::Code(code), _) | Self::Pixel(code, _) => Some(code),
            Self::Vertex(VertexProgram::Screen(_), _) => None,
        }
    }

    /// The vertex outputs a vertex shader writes, a bit for each location.
    #[must_use]
    pub fn provided(&self) -> u32 {
        match self {
            Self::Vertex(VertexProgram::Code(code), _) => code.provided(),
            Self::Vertex(VertexProgram::Screen(vertices), _) => vertex::provided(vertices),
            Self::Pixel(..) => 0,
        }
    }

    /// Translates the shader.
    ///
    /// # Errors
    ///
    /// Fails when the code does something no version knows.
    pub fn compile(&self) -> Result<Compiled> {
        let stage = self.stage();
        let (interface, adaptation) = (Interface::default(), Adaptation::default());
        let emitter = Emitter::new(stage, &interface, &adaptation, Processor::default());
        let mut machine = Machine::new(emitter);
        match self {
            Self::Vertex(program, state) => {
                match program {
                    VertexProgram::Code(code) => machine.run(code, &state.shapes, None)?,
                    VertexProgram::Screen(vertices) => vertex::build(&mut machine, vertices),
                }
                machine.finish_vertex(state);
            }
            Self::Pixel(code, state) => {
                machine.expect_pixel(state);
                machine.run(code, &state.shapes, Some(state))?;
                machine.finish_pixel(state, code.version());
            }
        }
        Ok(machine.into_compiled())
    }
}

impl Machine<'_> {
    fn into_compiled(self) -> Compiled {
        let stage = self.emit.stage;
        let typed = Binding::Typed {
            is_buffer: false,
            is_array: false,
        };
        let shapes = self
            .textures
            .iter()
            .map(|(register, sampled)| (*register, sampled.shape()))
            .collect();
        let resources: BTreeMap<u32, Binding> = self
            .textures
            .keys()
            .map(|register| (*register, typed))
            .collect();
        Compiled {
            stage,
            samplers: resources
                .keys()
                .fold(0, |all, register| all | 1 << register),
            constant_buffers: self.used_buffers,
            resources,
            unordered: BTreeMap::new(),
            changed: BTreeSet::new(),
            counters: 0,
            tessellation: Tessellation::default(),
            shapes,
            wave_sizes: None,
            spirv: self.emit.build.finish(stage.model()),
        }
    }
}

fn unknown(what: impl Into<String>) -> Error {
    Error::Unsupported(what.into())
}
