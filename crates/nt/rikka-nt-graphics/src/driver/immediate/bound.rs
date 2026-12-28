use std::sync::atomic::Ordering;

use ash::vk;
use rikka_nt_shader::{Adaptation, Component, Stage};

use super::query::Query;
use super::resource::Resource;
use super::shader::Shader;
use super::view::{ShaderView, TargetView};
use crate::driver::state::{Blend, DepthRequest, InputLayout, RasterRequest, Sampler, TARGETS};
use crate::gpu::Numbers;

pub(in crate::driver) const STAGES: [Stage; 6] = [
    Stage::Vertex,
    Stage::Hull,
    Stage::Domain,
    Stage::Geometry,
    Stage::Pixel,
    Stage::Compute,
];
pub(in crate::driver) const GRAPHICS_STAGES: usize = 5;
pub(in crate::driver) const CONSTANT_BUFFERS: usize = 14;
pub(in crate::driver) const RESOURCES: usize = 128;
pub(in crate::driver) const SAMPLERS: usize = 16;
pub(in crate::driver) const VIEWS: usize = 64;
pub(in crate::driver) const VERTEX_BUFFERS: usize = 32;
pub(in crate::driver) const VIEWPORTS: usize = 16;
pub(in crate::driver) const STREAMS: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::driver) struct Dirty(u32);

impl Dirty {
    const EACH_STAGE: u32 = (1 << STAGES.len()) - 1;
    const VIEWS_SHIFT: u32 = 21;
    pub(in crate::driver) const TARGETS: Self = Self(1 << 8);
    pub(in crate::driver) const SHADERS: Self = Self(1 << 9);
    pub(in crate::driver) const VIEWPORTS: Self = Self(1 << 10);
    pub(in crate::driver) const RASTER: Self = Self(1 << 11);
    pub(in crate::driver) const DEPTH: Self = Self(1 << 12);
    pub(in crate::driver) const BLEND: Self = Self(1 << 13);
    pub(in crate::driver) const INPUT: Self = Self(1 << 14);
    pub(in crate::driver) const VERTICES: Self = Self(1 << 15);
    pub(in crate::driver) const INDICES: Self = Self(1 << 16);
    pub(in crate::driver) const TOPOLOGY: Self = Self(1 << 17);
    pub(in crate::driver) const DESCRIPTOR_BUFFER: Self = Self(1 << 18);
    pub(in crate::driver) const STATIC: Self = Self(1 << 19);
    pub(in crate::driver) const STREAMS: Self = Self(1 << 20);
    pub(in crate::driver) const ALL_SETS: Self =
        Self(Self::EACH_STAGE | Self::EACH_STAGE << Self::VIEWS_SHIFT);
    pub(in crate::driver) const ALL: Self = Self::ALL_SETS
        .and(Self::TARGETS)
        .and(Self::SHADERS)
        .and(Self::VIEWPORTS)
        .and(Self::RASTER)
        .and(Self::DEPTH)
        .and(Self::BLEND)
        .and(Self::INPUT)
        .and(Self::VERTICES)
        .and(Self::INDICES)
        .and(Self::TOPOLOGY)
        .and(Self::DESCRIPTOR_BUFFER)
        .and(Self::STATIC)
        .and(Self::STREAMS);
    pub(in crate::driver) const NONE: Self = Self(0);
    pub(in crate::driver) const STATE_OBJECTS: Self = Self::ALL_SETS
        .and(Self::INPUT)
        .and(Self::RASTER)
        .and(Self::VIEWPORTS)
        .and(Self::DEPTH)
        .and(Self::BLEND);

    pub(in crate::driver) const fn constants(stage: Stage) -> Self {
        Self(1 << stage as u32)
    }

    pub(in crate::driver) const fn views(stage: Stage) -> Self {
        Self(Self::constants(stage).0 << Self::VIEWS_SHIFT)
    }

    pub(in crate::driver) const fn set(stage: Stage) -> Self {
        Self::constants(stage).and(Self::views(stage))
    }

    pub(in crate::driver) const fn when(self, has_changed: bool) -> Self {
        if has_changed { self } else { Self::NONE }
    }

    pub(in crate::driver) const fn and(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub(in crate::driver) const fn has(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    pub(in crate::driver) fn clear(&mut self, other: Self) {
        self.0 &= !other.0;
    }

    pub(in crate::driver) fn take(&mut self, other: Self) -> bool {
        let had = self.has(other);
        self.clear(other);
        had
    }
}

impl Dirty {
    pub(in crate::driver) fn follows(self, resource: &Resource) {
        let users = &resource.users;
        if users.load(Ordering::Relaxed) & self.0 != self.0 {
            users.fetch_or(self.0, Ordering::Relaxed);
        }
    }

    pub(in crate::driver) fn users_of(resource: &Resource) -> Self {
        Self(resource.users.load(Ordering::Relaxed))
    }
}

impl std::ops::BitOrAssign for Dirty {
    fn bitor_assign(&mut self, other: Self) {
        self.0 |= other.0;
    }
}

pub(in crate::driver) trait Slotted {
    fn is_same(&self, other: &Self) -> bool;
}

impl<T> Slotted for &'static T {
    fn is_same(&self, other: &Self) -> bool {
        std::ptr::eq(*self, *other)
    }
}

impl<T: Slotted> Slotted for Option<T> {
    fn is_same(&self, other: &Self) -> bool {
        match (self, other) {
            (Some(one), Some(other)) => one.is_same(other),
            (None, None) => true,
            _ => false,
        }
    }
}

pub(in crate::driver) fn exchange<T: Slotted>(slot: &mut T, thing: T) -> bool {
    let has_changed = !slot.is_same(&thing);
    if has_changed {
        *slot = thing;
    }
    has_changed
}

pub(in crate::driver) fn put<T: Slotted + Copy>(
    slots: &mut [Option<T>],
    first: u32,
    things: &[Option<T>],
) -> bool {
    let mut has_changed = false;
    for (slot, thing) in slots.iter_mut().skip(first as usize).zip(things) {
        has_changed |= exchange(slot, *thing);
    }
    has_changed
}

#[derive(Clone, Copy, Debug)]
pub(in crate::driver) enum Constants {
    Bound {
        resource: &'static Resource,
        offset: u64,
        len: u64,
    },
    Loose {
        address: u64,
        len: u64,
    },
}

impl Slotted for Constants {
    fn is_same(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Bound {
                    resource,
                    offset,
                    len,
                },
                Self::Bound {
                    resource: other,
                    offset: other_offset,
                    len: other_len,
                },
            ) => resource.is_same(other) && (offset, len) == (other_offset, other_len),
            _ => false,
        }
    }
}

#[derive(Debug)]
pub(in crate::driver) struct StageBindings {
    pub(in crate::driver) shader: Option<&'static Shader>,
    pub(in crate::driver) constants: [Option<Constants>; CONSTANT_BUFFERS],
    pub(in crate::driver) resources: [Option<&'static ShaderView>; RESOURCES],
    pub(in crate::driver) samplers: [Option<&'static Sampler>; SAMPLERS],
}

pub(in crate::driver) type Blanks = [&'static ShaderView; 3];

impl Default for StageBindings {
    fn default() -> Self {
        Self {
            shader: None,
            constants: [None; CONSTANT_BUFFERS],
            resources: [None; RESOURCES],
            samplers: [None; SAMPLERS],
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(in crate::driver) enum Origin {
    Resource(&'static Resource),
    Loose {
        buffer: vk::Buffer,
        offset: u64,
        len: u64,
    },
}

impl Slotted for Origin {
    fn is_same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Resource(one), Self::Resource(other)) => one.is_same(other),
            _ => false,
        }
    }
}

impl Origin {
    pub(in crate::driver) fn resource(self) -> Option<&'static Resource> {
        match self {
            Self::Resource(resource) => Some(resource),
            Self::Loose { .. } => None,
        }
    }

    pub(in crate::driver) fn followed_by(self, dirty: Dirty) {
        if let Some(resource) = self.resource() {
            dirty.follows(resource);
        }
    }

    pub(in crate::driver) fn place(self) -> Option<(vk::Buffer, u64, u64)> {
        match self {
            Self::Resource(resource) => {
                let place = resource.buffer()?;
                Some((place.raw, place.offset, resource.len))
            }
            Self::Loose {
                buffer,
                offset,
                len,
            } => Some((buffer, offset, len)),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(in crate::driver) struct VertexBuffer {
    pub(in crate::driver) origin: Origin,
    pub(in crate::driver) offset: u64,
}

impl Slotted for VertexBuffer {
    fn is_same(&self, other: &Self) -> bool {
        self.offset == other.offset && self.origin.is_same(&other.origin)
    }
}

#[derive(Clone, Copy, Debug)]
pub(in crate::driver) struct StreamTarget {
    pub(in crate::driver) resource: &'static Resource,
    pub(in crate::driver) offset: u64,
    pub(in crate::driver) appends: bool,
}

#[derive(Clone, Copy, Debug)]
pub(in crate::driver) struct Predicate {
    pub(in crate::driver) query: &'static Query,
    pub(in crate::driver) is_inverted: bool,
}

#[derive(Clone, Copy, Debug)]
pub(in crate::driver) struct IndexBuffer {
    pub(in crate::driver) origin: Origin,
    pub(in crate::driver) offset: u64,
    pub(in crate::driver) kind: vk::IndexType,
}

impl Slotted for IndexBuffer {
    fn is_same(&self, other: &Self) -> bool {
        (self.offset, self.kind) == (other.offset, other.kind) && self.origin.is_same(&other.origin)
    }
}

#[derive(Debug)]
pub(in crate::driver) struct Bound {
    pub(in crate::driver) stages: [StageBindings; STAGES.len()],
    shaders: [Option<&'static Shader>; GRAPHICS_STAGES],
    pub(in crate::driver) unordered: [Option<&'static ShaderView>; VIEWS],
    pub(in crate::driver) has_unordered: bool,
    pub(in crate::driver) compute_unordered: [Option<&'static ShaderView>; VIEWS],
    pub(in crate::driver) targets: [Option<&'static TargetView>; TARGETS],
    pub(in crate::driver) depth: Option<&'static TargetView>,
    pub(in crate::driver) blanks: Option<Blanks>,
    pub(in crate::driver) layout: Option<&'static InputLayout>,
    pub(in crate::driver) vertices: [Option<VertexBuffer>; VERTEX_BUFFERS],
    pub(in crate::driver) strides: [u32; VERTEX_BUFFERS],
    pub(in crate::driver) indices: Option<IndexBuffer>,
    pub(in crate::driver) topology: u32,
    pub(in crate::driver) restarts_strips: bool,
    pub(in crate::driver) viewports: [vk::Viewport; VIEWPORTS],
    pub(in crate::driver) viewport_count: usize,
    pub(in crate::driver) scissors: [vk::Rect2D; VIEWPORTS],
    pub(in crate::driver) blend: Option<&'static Blend>,
    pub(in crate::driver) blend_constants: [f32; 4],
    pub(in crate::driver) sample_mask: u32,
    pub(in crate::driver) depth_state: Option<&'static DepthRequest>,
    pub(in crate::driver) stencil_reference: u32,
    pub(in crate::driver) raster: Option<&'static RasterRequest>,
    pub(in crate::driver) streams: [Option<StreamTarget>; STREAMS],
    pub(in crate::driver) predicate: Option<Predicate>,
}

impl Default for Bound {
    fn default() -> Self {
        Self {
            stages: std::array::from_fn(|_| StageBindings::default()),
            shaders: [None; GRAPHICS_STAGES],
            unordered: [None; VIEWS],
            has_unordered: false,
            compute_unordered: [None; VIEWS],
            targets: [None; TARGETS],
            depth: None,
            blanks: None,
            layout: None,
            vertices: [None; VERTEX_BUFFERS],
            strides: [0; VERTEX_BUFFERS],
            indices: None,
            topology: 0,
            restarts_strips: true,
            viewports: [vk::Viewport::default(); VIEWPORTS],
            viewport_count: 0,
            scissors: [vk::Rect2D::default(); VIEWPORTS],
            blend: None,
            blend_constants: [1.0; 4],
            sample_mask: u32::MAX,
            depth_state: None,
            stencil_reference: 0,
            raster: None,
            streams: [None; STREAMS],
            predicate: None,
        }
    }
}

impl Bound {
    pub(in crate::driver) fn stage(&self, stage: Stage) -> &StageBindings {
        &self.stages[stage as usize]
    }

    pub(in crate::driver) fn shader(&self, stage: Stage) -> Option<&'static Shader> {
        if stage == Stage::Compute {
            self.stage(stage).shader
        } else {
            self.shaders[stage as usize]
        }
    }

    pub(in crate::driver) fn settle_shaders(&mut self) -> bool {
        let mut shaders = self.shaders;
        for (shader, stage) in shaders.iter_mut().zip(&self.stages) {
            *shader = stage.shader;
        }
        let geometry = Stage::Geometry as usize;
        let capture = shaders[geometry].filter(|shader| shader.only_captures());
        if let Some(capture) = capture.and_then(|shader| shader.capture.as_ref()) {
            shaders[geometry] = None;
            let domain = Stage::Domain as usize;
            let last = if shaders[domain].is_some() {
                domain
            } else {
                Stage::Vertex as usize
            };
            let adaptation = Adaptation {
                streams: capture.streams.clone(),
                ..Adaptation::default()
            };
            shaders[last] = shaders[last].and_then(|shader| shader.adapted(&adaptation));
        }
        let pixel = &mut shaders[Stage::Pixel as usize];
        if let Some(shader) = *pixel {
            let numbers = |target: Option<&TargetView>| {
                target.map(|target| match target.numbers {
                    Numbers::Signed => Component::Signed,
                    Numbers::Unsigned => Component::Unsigned,
                    Numbers::Real => Component::Float,
                })
            };
            let adaptation = Adaptation {
                targets: shader.targets(self.targets.map(numbers)),
                has_second_color: self.blend.is_some_and(Blend::has_second_color),
                ..Adaptation::default()
            };
            *pixel = shader.adapted(&adaptation);
        }
        let number = |shader: &Option<&Shader>| shader.map(|shader| shader.number);
        let has_changed = !shaders
            .iter()
            .map(number)
            .eq(self.shaders.iter().map(number));
        self.shaders = shaders;
        has_changed
    }

    pub(in crate::driver) fn attached(&self) -> impl Iterator<Item = &'static TargetView> {
        self.targets.iter().flatten().copied().chain(self.depth)
    }

    pub(in crate::driver) fn target_count(&self) -> usize {
        let last = self.targets.iter().rposition(Option::is_some);
        last.map_or(0, |last| last + 1)
    }

    pub(in crate::driver) fn drawn_stream(&self) -> Option<u32> {
        let geometry = self.stage(Stage::Geometry).shader;
        geometry
            .and_then(|shader| shader.capture.as_ref())
            .map_or(Some(0), |capture| capture.drawn)
    }
}
