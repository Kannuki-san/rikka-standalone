use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::emit::Roots;
use crate::legacy;
use crate::{Error, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Stage {
    Vertex,
    Hull,
    Domain,
    Geometry,
    Pixel,
    Compute,
    RayGeneration,
    Miss,
    ClosestHit,
    AnyHit,
    Intersection,
    Callable,
    /// Decides how many groups of mesh shaders run.
    Amplification,
    Mesh,
}

/// The type a register of an interface is declared with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Component {
    Unsigned,
    Signed,
    #[default]
    Float,
}

/// Part of a register that passes between stages.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Element {
    /// What the system uses it for, as `D3D10_SB_NAME` numbers it.
    pub system_value: u32,
    pub register: u32,
    pub mask: u8,
    pub component: Component,
}

/// What a shader takes and gives, which bytecode without its container leaves
/// out.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Interface {
    pub inputs: Vec<Element>,
    pub outputs: Vec<Element>,
    pub patch: Vec<Element>,
}

/// A register through which shaders see something the program bound. Views
/// have one for each kind of thing they may show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Constants(u32),
    Sampler(u32),
    Texture(u32),
    /// Texels of a buffer.
    Texels(u32),
    /// Bytes of a buffer.
    Memory(u32),
    /// These three again, for unordered views.
    OpenTexture(u32),
    OpenTexels(u32),
    OpenMemory(u32),
    /// The counter of an unordered view.
    Counter(u32),
}

const RESOURCES: u32 = 128;
const UNORDERED: u32 = 64;

type SlotKind = (fn(u32) -> Slot, u32, u32);

const KINDS: [SlotKind; 9] = [
    (Slot::Constants, 14, 4),
    (Slot::Sampler, 16, 4),
    (Slot::Texture, RESOURCES, 16),
    (Slot::Texels, RESOURCES, 0),
    (Slot::Memory, RESOURCES, 0),
    (Slot::OpenTexture, UNORDERED, 0),
    (Slot::OpenTexels, UNORDERED, 0),
    (Slot::OpenMemory, UNORDERED, 0),
    (Slot::Counter, UNORDERED, 0),
];

impl Slot {
    fn split(self) -> (usize, u32) {
        match self {
            Self::Constants(number) => (0, number),
            Self::Sampler(number) => (1, number),
            Self::Texture(number) => (2, number),
            Self::Texels(number) => (3, number),
            Self::Memory(number) => (4, number),
            Self::OpenTexture(number) => (5, number),
            Self::OpenTexels(number) => (6, number),
            Self::OpenMemory(number) => (7, number),
            Self::Counter(number) => (8, number),
        }
    }

    /// All registers in the order of their bindings, those used most in front
    /// so that descriptors lie close together.
    pub fn all() -> impl Iterator<Item = Self> {
        let first = KINDS
            .into_iter()
            .flat_map(|(kind, _, common)| (0..common).map(kind));
        let rest = KINDS
            .into_iter()
            .flat_map(|(kind, count, common)| (common..count).map(kind));
        first.chain(rest)
    }

    /// Where the register is bound in the descriptor set of its stage, which
    /// is the same for every shader.
    pub fn binding(self) -> u32 {
        let (kind, number) = self.split();
        let sum =
            |of: fn(&SlotKind) -> u32, kinds: &[SlotKind]| -> u32 { kinds.iter().map(of).sum() };
        let (_, _, common) = KINDS[kind];
        if number < common {
            sum(|(_, _, common)| *common, &KINDS[..kind]) + number
        } else {
            sum(|(_, _, common)| *common, &KINDS)
                + sum(|(_, count, common)| count - common, &KINDS[..kind])
                + number
                - common
        }
    }
}

/// How a shader sees a resource or an unordered view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Binding {
    /// Texels, of a texture or of a buffer.
    Typed { is_buffer: bool, is_array: bool },
    /// Bytes, raw or in structures.
    Memory,
}

/// A part of a register that goes to a stream output buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StreamOutput {
    pub stream: u32,
    pub buffer: u32,
    pub stride: u32,
    pub offset: u32,
    pub register: u32,
    pub mask: u8,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Tessellation {
    pub input_points: u32,
    pub output_points: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Primitive {
    Points,
    Lines,
    Triangles,
}

/// A translated shader and the registers it uses.
#[derive(Clone, Debug)]
pub struct Compiled {
    pub stage: Stage,
    pub spirv: Vec<u32>,
    pub constant_buffers: u32,
    pub samplers: u32,
    pub resources: BTreeMap<u32, Binding>,
    /// What textures of Direct3D 9 look like, where the shader has them so.
    pub shapes: BTreeMap<u32, legacy::Shape>,
    pub unordered: BTreeMap<u32, Binding>,
    /// Which of the unordered views it changes; it only reads the others.
    pub changed: BTreeSet<u32>,
    pub counters: u64,
    pub tessellation: Tessellation,
    /// The least and the most lanes a wave may have, when the shader says so.
    pub wave_sizes: Option<(u32, u32)>,
}

impl Stage {
    pub(crate) fn from_number(number: u32) -> Result<Self> {
        Ok(match number {
            0 => Self::Pixel,
            1 => Self::Vertex,
            2 => Self::Geometry,
            3 => Self::Hull,
            4 => Self::Domain,
            5 => Self::Compute,
            7 => Self::RayGeneration,
            8 => Self::Intersection,
            9 => Self::AnyHit,
            10 => Self::ClosestHit,
            11 => Self::Miss,
            12 => Self::Callable,
            13 => Self::Mesh,
            14 => Self::Amplification,
            number => return Err(Error::UnknownStage(number)),
        })
    }

    pub(crate) fn model(self) -> u32 {
        match self {
            Self::Vertex => 0,
            Self::Hull => 1,
            Self::Domain => 2,
            Self::Geometry => 3,
            Self::Pixel => 4,
            Self::Compute => 5,
            Self::RayGeneration => 5313,
            Self::Intersection => 5314,
            Self::AnyHit => 5315,
            Self::ClosestHit => 5316,
            Self::Miss => 5317,
            Self::Callable => 5318,
            Self::Amplification => 5364,
            Self::Mesh => 5365,
        }
    }

    /// Whether shaders of the stage run for rays.
    #[must_use]
    pub fn is_for_rays(self) -> bool {
        matches!(
            self,
            Self::RayGeneration
                | Self::Miss
                | Self::ClosestHit
                | Self::AnyHit
                | Self::Intersection
                | Self::Callable
        )
    }

    /// The number of the descriptor set with the stage's registers; the stages
    /// most draws have come first.
    #[must_use]
    pub fn set(self) -> u32 {
        match self {
            Self::Vertex
            | Self::Compute
            | Self::RayGeneration
            | Self::Miss
            | Self::ClosestHit
            | Self::AnyHit
            | Self::Intersection
            | Self::Callable
            | Self::Amplification
            | Self::Mesh => 0,
            Self::Pixel => 1,
            Self::Geometry => 2,
            Self::Hull => 3,
            Self::Domain => 4,
        }
    }
}

/// Where a pixel shader finds something a mesh shader gives a primitive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PrimitiveSource {
    Location {
        location: u32,
        /// The first component of it there.
        component: u32,
    },
    /// The system has it.
    System,
}

/// A part of a register of a pixel shader that is the same all over a
/// primitive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PrimitiveInput {
    pub register: u32,
    pub mask: u8,
    pub source: PrimitiveSource,
}

/// What a processor understands beyond the SPIR-V every one does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Processor {
    /// Pointers made of a structure's number and bytes, as
    /// `SPV_NV_raw_access_chains` has them.
    pub has_byte_pointers: bool,
    /// Whether it can be told to keep infinities, what is no number and the
    /// sign of zero in numbers of 32 bits, as Direct3D since 10 demands.
    pub keeps_special_numbers: bool,
    /// Uniform buffers whose address is in the root arguments, bound in the set
    /// [`sets::ROOT_CONSTANTS`] under the word it starts at.
    ///
    /// [`sets::ROOT_CONSTANTS`]: crate::sets::ROOT_CONSTANTS
    pub binds_root_constants: bool,
    /// Whether the first word of a note tells where in the set
    /// [`sets::LONG_TEXELS`] the view is, which has the index of the resource
    /// there otherwise.
    ///
    /// [`sets::LONG_TEXELS`]: crate::sets::LONG_TEXELS
    pub notes_long_texels: bool,
    /// Whether it knows derivatives in compute shaders by the extension of
    /// Khronos, not by that of NVIDIA.
    pub derives_as_khronos: bool,
}

/// What a shader is made for beyond its bytecode, since Direct3D lets state
/// decide what Vulkan wants to know beforehand.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Adaptation {
    /// What goes to stream output buffers.
    pub streams: Vec<StreamOutput>,
    /// The kinds of numbers the render targets hold.
    pub targets: [Component; 8],
    /// Where a root signature has what the shader sees; nothing where every
    /// register has a [`Slot`].
    pub roots: Option<Arc<Roots>>,
    /// What shaders for rays find behind their identifier in a table.
    pub record: Option<Arc<Roots>>,
    /// What a mesh shader gives a pixel shader for each primitive.
    pub primitive_inputs: Vec<PrimitiveInput>,
    /// Whether the second output is a second color to blend with the first.
    pub has_second_color: bool,
}
