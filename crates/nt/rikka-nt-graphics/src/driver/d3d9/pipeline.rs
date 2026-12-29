use std::hash::Hash;

use rikka_nt_shader::legacy::{
    CLIP_PLANES, Fog, LegacyShader, PixelState, SAMPLERS, STAGES, Shape, VertexProgram, VertexState,
};
use rikka_vulkan::vk;
use rustc_hash::FxHashMap;

use super::constants::{Place, Row, Switches, environment};
use super::declaration::{Declaration, EMPTY_STREAM, screen_inputs};
use super::formats::LegacyFormat;
use super::program::{Program, Shaders};
use super::state::{Changes, FIRST_VERTEX_SLOT, SLOTS, State, TARGETS, depth_step, render, stage};
use super::surface::Surface;
use crate::driver::immediate::bound::{
    Constants, Dirty, IndexBuffer, Origin, VERTEX_BUFFERS, VertexBuffer, exchange, put,
};
use crate::driver::immediate::context::{Context, Garbage};
use crate::driver::immediate::draw::Drawn;
use crate::driver::immediate::recorder::Recording;
use crate::driver::state::{
    Blend, BlendRequest, DepthRequest, InputLayout, RasterRequest, Sampler,
};
use crate::gpu::{Device, Error, SamplerKey};
use rikka_nt_shader::Stage;

const VERTEX: usize = Stage::Vertex as usize;
const PIXEL: usize = Stage::Pixel as usize;
pub(super) const STREAMS: usize = EMPTY_STREAM as usize;

#[derive(Debug)]
struct Known<K, T>(FxHashMap<K, Box<T>>);

impl<K, T> Default for Known<K, T> {
    fn default() -> Self {
        Self(FxHashMap::default())
    }
}

impl<K: Hash + Eq, T: 'static> Known<K, T> {
    fn get(
        &mut self,
        key: K,
        make: impl FnOnce(&K) -> Result<T, Error>,
    ) -> Result<&'static T, Error> {
        use std::collections::hash_map::Entry;
        let object = match self.0.entry(key) {
            Entry::Occupied(known) => known.into_mut(),
            Entry::Vacant(room) => {
                let made = make(room.key())?;
                room.insert(Box::new(made))
            }
        };
        Ok(unsafe { &*std::ptr::from_ref(&**object) })
    }
}

type BlendBytes = [u8; size_of::<BlendRequest>()];
type DepthBytes = [u8; size_of::<DepthRequest>()];
type RasterBytes = [u8; size_of::<RasterRequest>()];

fn bytes_of<T: rikka_nt_abi::Plain, const LEN: usize>(value: &T) -> [u8; LEN] {
    const { assert!(LEN == size_of::<T>()) };
    unsafe { std::ptr::from_ref(value).cast::<[u8; LEN]>().read() }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Stream {
    pub(super) buffer: Option<VertexBuffer>,
    pub(super) stride: u32,
    pub(super) frequency: u32,
}

impl Default for Stream {
    fn default() -> Self {
        Self {
            buffer: None,
            stride: 0,
            frequency: 1,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct LooseStream {
    pub(super) index: usize,
    pub(super) origin: Origin,
    pub(super) stride: u32,
}

const GIVES_INSTANCES: u32 = 1 << 31;
const COUNTS_INSTANCES: u32 = 1 << 30;

#[derive(Debug)]
pub(super) struct Numbers {
    pub(super) rows: Box<[Row; 256]>,
    pub(super) switches: Switches,
}

impl Default for Numbers {
    fn default() -> Self {
        Self {
            rows: Box::new([[0.0; 4]; 256]),
            switches: Switches::default(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Slots(u32);

impl Slots {
    const ALL: Self = Self((1 << SLOTS) - 1);

    fn has(self, slot: usize) -> bool {
        self.0 & 1 << slot != 0
    }

    fn add(&mut self, slot: usize) {
        self.0 |= 1 << slot;
    }

    fn remove(&mut self, slot: usize) {
        self.0 &= !(1 << slot);
    }

    fn first(self) -> Option<usize> {
        (self.0 != 0).then(|| self.0.trailing_zeros() as usize)
    }
}

type LayoutKey = (u64, u64, [u32; STREAMS]);

pub(super) struct Pipeline {
    pub(super) context: Context,
    pub(super) state: State,
    pub(super) has_perspective: bool,
    pub(super) numbers: [Numbers; 2],
    pub(super) planes: [Row; CLIP_PLANES],
    pub(super) place: Place,
    pub(super) scissors: vk::Rect2D,
    pub(super) declaration: Option<&'static Declaration>,
    pub(super) vertex_program: Option<&'static Program>,
    pub(super) pixel_program: Option<&'static Program>,
    textures: [Option<&'static Surface>; SLOTS],
    changed_views: Slots,
    changed_samplers: Slots,
    pub(super) targets: [Option<(&'static Surface, u32)>; TARGETS],
    pub(super) depth: Option<&'static Surface>,
    pub(super) streams: [Stream; STREAMS],
    pub(super) indices: Option<IndexBuffer>,
    pub(super) changes: Changes,
    has_points: bool,
    blanks: Vec<&'static Surface>,
    provided: u32,
    written: u64,
    shaders: Shaders,
    layouts: Known<LayoutKey, InputLayout>,
    blends: Known<BlendBytes, Blend>,
    depths: Known<DepthBytes, DepthRequest>,
    rasters: Known<RasterBytes, RasterRequest>,
    samplers: Known<SamplerKey, Sampler>,
}

impl Recording for Pipeline {
    fn context(&mut self) -> &mut Context {
        &mut self.context
    }

    fn close(&mut self) {
        for bindings in &mut self.context.bound.stages {
            bindings.shader = None;
        }
        for shader in self.shaders.clear() {
            self.context.discard(Garbage::Shader(shader));
        }
        for blank in self.blanks.drain(..) {
            let blank = unsafe { Box::from_raw(std::ptr::from_ref(blank).cast_mut()) };
            for garbage in blank.into_garbage() {
                self.context.discard(garbage);
            }
        }
        self.context.close();
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Primitives {
    pub(super) kind: u32,
    pub(super) count: u32,
}

impl Primitives {
    const POINTS: u32 = 1;

    pub(super) fn vertex_count(self) -> u32 {
        const LINES: u32 = 2;
        const LINE_STRIP: u32 = 3;
        const TRIANGLES: u32 = 4;
        match self.kind {
            Self::POINTS => self.count,
            LINES => self.count * 2,
            LINE_STRIP => self.count + 1,
            TRIANGLES => self.count * 3,
            _ => self.count + 2,
        }
    }
}

impl Pipeline {
    pub(super) fn new(mut context: Context) -> Self {
        context.bound.restarts_strips = false;
        context.bound.viewport_count = 1;
        Self {
            context,
            state: State::default(),
            has_perspective: false,
            numbers: Default::default(),
            planes: [[0.0; 4]; CLIP_PLANES],
            place: Place {
                depths: [0.0, 1.0],
                ..Place::default()
            },
            scissors: vk::Rect2D::default(),
            declaration: None,
            vertex_program: None,
            pixel_program: None,
            textures: [None; SLOTS],
            changed_views: Slots::ALL,
            changed_samplers: Slots::ALL,
            targets: [None; TARGETS],
            depth: None,
            streams: [Stream::default(); STREAMS],
            indices: None,
            changes: Changes::ALL,
            has_points: false,
            blanks: Vec::new(),
            provided: 0,
            written: 0,
            shaders: Shaders::default(),
            layouts: Known::default(),
            blends: Known::default(),
            depths: Known::default(),
            rasters: Known::default(),
            samplers: Known::default(),
        }
    }

    fn vertex_code(&self) -> Option<&'static Program> {
        let is_transformed = self.declaration.is_some_and(Declaration::is_transformed);
        self.vertex_program.filter(|_| !is_transformed)
    }

    fn settle_targets(&mut self) {
        let device = self.context.device;
        let is_srgb = self.state.is_on(render::SRGB_WRITE);
        let mut targets = [None; crate::driver::state::TARGETS];
        for (target, bound) in targets.iter_mut().zip(self.targets) {
            *target = bound.and_then(|(surface, part)| surface.target(device, part, is_srgb));
        }
        let depth = self
            .depth
            .and_then(|surface| surface.target(device, 0, false));
        let bound = &mut self.context.bound;
        let has_new_targets = put(&mut bound.targets, 0, &targets);
        let has_new_depth = exchange(&mut bound.depth, depth);
        self.context.dirty |= Dirty::TARGETS.when(has_new_targets || has_new_depth);
    }

    fn settle_viewport(&mut self) {
        let Place {
            corner: [x, y],
            size: [width, height],
            depths: [min_depth, max_depth],
        } = self.place;
        let bound = &mut self.context.bound;
        bound.viewports[0] = vk::Viewport {
            x,
            y,
            width,
            height,
            min_depth,
            max_depth,
        };
        bound.scissors[0] = self.scissors;
        self.context.dirty |= Dirty::VIEWPORTS;
    }

    fn settle_blend(&mut self) -> Result<(), Error> {
        let first = self.targets[0].and_then(|(surface, _)| surface.format);
        let has_alpha = first.is_none_or(LegacyFormat::has_alpha);
        let asked = self.state.blend(has_alpha);
        let blend = self
            .blends
            .get(bytes_of(&asked), |_| Ok(Blend::new(&asked)))?;
        let bound = &mut self.context.bound;
        bound.blend = Some(blend);
        let factor = self.state.render[render::BLEND_FACTOR];
        bound.blend_constants = super::state::color_of(factor);
        self.context.dirty |= Dirty::BLEND;
        Ok(())
    }

    fn settle_depth(&mut self) -> Result<(), Error> {
        let asked = self.state.depth();
        let state = self.depths.get(bytes_of(&asked), |_| Ok(asked))?;
        let bound = &mut self.context.bound;
        bound.depth_state = Some(state);
        bound.stencil_reference = self.state.render[render::STENCIL_REFERENCE];
        self.context.dirty |= Dirty::DEPTH;
        Ok(())
    }

    fn settle_raster(&mut self) -> Result<(), Error> {
        let step = self
            .depth
            .and_then(Surface::plain_format)
            .map_or(1.0, |format| depth_step(&format));
        let is_transformed = self.declaration.is_some_and(Declaration::is_transformed);
        let asked = self.state.raster(step, !is_transformed);
        let raster = self.rasters.get(bytes_of(&asked), |_| Ok(asked))?;
        let bound = &mut self.context.bound;
        bound.raster = Some(raster);
        bound.sample_mask = if self.state.is_on(render::SAMPLES) {
            self.state.render[render::SAMPLE_MASK]
        } else {
            u32::MAX
        };
        self.context.dirty |= Dirty::RASTER;
        Ok(())
    }

    fn make_blanks(&mut self) -> Result<(), Error> {
        let device = self.context.device;
        for shape in [Shape::Plane, Shape::Cube, Shape::Space] {
            let blank: &'static Surface = Box::leak(Box::new(Surface::blank(device, shape)?));
            if let Some(resource) = blank.resource {
                self.context.welcome(resource, false);
            }
            self.blanks.push(blank);
        }
        let views: Option<Vec<_>> = self
            .blanks
            .iter()
            .map(|blank| blank.view(device, false))
            .collect();
        self.context.bound.blanks = views.and_then(|views| views.try_into().ok());
        Ok(())
    }

    fn settle_textures(&mut self) -> Result<(), Error> {
        let device = self.context.device;
        if self.blanks.is_empty() {
            self.make_blanks()?;
        }
        while let Some(slot) = self.changed_views.first() {
            self.settle_slot(device, slot)?;
            self.changed_views.remove(slot);
        }
        Ok(())
    }

    pub(super) fn set_texture(
        &mut self,
        slot: usize,
        texture: Option<&'static Surface>,
    ) -> Changes {
        let before = self.textures[slot];
        if !exchange(&mut self.textures[slot], texture) {
            return Changes::NONE;
        }
        self.changed_views.add(slot);
        let look = |surface: Option<&Surface>| {
            surface.map(|surface| (surface.kind, surface.format.map(LegacyFormat::compares)))
        };
        if look(before) == look(texture) {
            return Changes::TEXTURES;
        }
        self.changed_samplers.add(slot);
        Changes::TEXTURES.and(Changes::PROGRAMS)
    }

    pub(super) fn resample(&mut self, slot: usize) {
        self.changed_views.add(slot);
        self.changed_samplers.add(slot);
    }

    fn settle_slot(&mut self, device: &'static Device, slot: usize) -> Result<(), Error> {
        let (stage, register) = if slot >= FIRST_VERTEX_SLOT {
            (Stage::Vertex, slot - FIRST_VERTEX_SLOT)
        } else if slot < SAMPLERS {
            (Stage::Pixel, slot)
        } else {
            return Ok(());
        };
        let surface = self.textures[slot];
        let is_srgb = self.state.stages[slot][stage::SRGB] != 0;
        let view = surface.and_then(|surface| surface.view(device, is_srgb));
        let bindings = &mut self.context.bound.stages[stage as usize];
        bindings.resources[register] = view;
        let known = &mut bindings.samplers[register];
        let is_seen = surface.is_some() && self.changed_samplers.has(slot);
        if is_seen || known.is_none() {
            let format = surface.and_then(|surface| surface.format);
            let key = self
                .state
                .sampler(slot, format.is_some_and(LegacyFormat::compares));
            *known = Some(self.samplers.get(key, |key| Sampler::new(device, key))?);
        }
        if is_seen {
            self.changed_samplers.remove(slot);
        }
        self.context.dirty |= Dirty::views(stage);
        Ok(())
    }

    fn shapes<const N: usize>(&self, first: usize) -> [Shape; N] {
        std::array::from_fn(|index| {
            self.textures[first + index].map_or(Shape::Plane, |surface| surface.kind)
        })
    }

    fn vertex_shader(&self) -> Option<LegacyShader> {
        const WITHOUT_SHAPES: u32 = 2;
        let declaration = self.declaration?;
        let mut wanted = VertexState::default();
        let program = if declaration.is_transformed() {
            let vertices = declaration.on_screen(|stage| self.state.is_projected(stage));
            VertexProgram::Screen(vertices)
        } else {
            let code = &self.vertex_program?.code;
            let clip_planes = self.state.render[render::CLIP_PLANES] & 0x3f;
            wanted.clip_planes = clip_planes.count_ones() as u8;
            if code.version().0 < WITHOUT_SHAPES {
                wanted.shapes = self.shapes(FIRST_VERTEX_SLOT);
            }
            VertexProgram::Code(code.clone())
        };
        Some(LegacyShader::Vertex(program, wanted))
    }

    fn pixel_shader(&self, provided: u32) -> Option<LegacyShader> {
        const FIRST_WITH_SHAPES: u32 = 2;
        const FIRST_WITHOUT_FOG: u32 = 3;
        const FLAT: u32 = 1;
        const ALWAYS: u32 = 8;
        let state = &self.state;
        let code = &self.pixel_program?.code;
        let version = code.version().0;
        let compare = state.render[render::ALPHA_COMPARE];
        let fog = if version < FIRST_WITHOUT_FOG {
            state.fog()
        } else {
            Fog::None
        };
        let bits = |has: fn(&Surface) -> bool| {
            self.textures[..SAMPLERS]
                .iter()
                .enumerate()
                .filter(|(_, surface)| surface.is_some_and(has))
                .fold(0u32, |all, (index, _)| all | 1 << index)
        };
        let compares: fn(&Surface) -> bool =
            |surface| surface.format.is_some_and(LegacyFormat::compares);
        let wanted = PixelState {
            alpha_test: if state.is_on(render::ALPHA_TEST) && compare != ALWAYS {
                compare as u8
            } else {
                0
            },
            fog,
            has_eye_fog: !matches!(fog, Fog::None | Fog::Vertex) && self.has_perspective,
            is_flat: state.render[render::SHADE] == FLAT,
            is_point: self.has_points && state.is_on(render::POINT_SPRITES),
            provided,
            shapes: if version < FIRST_WITH_SHAPES {
                self.shapes(0)
            } else {
                [Shape::Plane; SAMPLERS]
            },
            shadows: bits(compares) as u16,
            projected: if version < FIRST_WITH_SHAPES {
                (0..STAGES)
                    .filter(|stage| state.is_projected(*stage))
                    .fold(0, |all, stage| all | 1 << stage)
            } else {
                0
            },
        };
        Some(LegacyShader::Pixel(code.clone(), wanted))
    }

    fn settle_programs(&mut self) {
        let device = self.context.device;
        if self.changes.take(Changes::VERTEX_PROGRAM)
            && let Some(wanted) = self.vertex_shader()
        {
            let provided = wanted.provided();
            let shader = self.shaders.get(device, wanted);
            let bound = &mut self.context.bound.stages[VERTEX].shader;
            if bound.is_none_or(|known| known.number != shader.number) {
                *bound = Some(shader);
                self.context.dirty |= Dirty::SHADERS.and(Dirty::set(Stage::Vertex));
                let constants = Changes::VERTEX_CONSTANTS.and(Changes::PLACEMENT);
                self.changes.add(constants);
            }
            if provided != self.provided {
                self.provided = provided;
                self.changes.add(Changes::PIXEL_PROGRAM);
            }
        }
        if self.changes.take(Changes::PIXEL_PROGRAM)
            && let Some(wanted) = self.pixel_shader(self.provided)
        {
            let shader = self.shaders.get(device, wanted);
            let bound = &mut self.context.bound.stages[PIXEL].shader;
            if bound.is_none_or(|known| known.number != shader.number) {
                *bound = Some(shader);
                self.context.dirty |= Dirty::SHADERS.and(Dirty::set(Stage::Pixel));
                self.changes.add(Changes::PIXEL_CONSTANTS);
            }
        }
    }

    fn settle_input(&mut self) -> Result<(), Error> {
        let Some(declaration) = self.declaration else {
            return Ok(());
        };
        let frequencies = self.streams.map(|stream| stream.frequency);
        let steps = frequencies.map(|frequency| {
            const STEPS: u32 = 0x3fff_ffff;
            (frequency & GIVES_INSTANCES != 0).then_some(frequency & STEPS)
        });
        let program = self.vertex_code();
        let key = (
            declaration.number,
            program.map_or(0, |program| program.number),
            frequencies,
        );
        let layout = self.layouts.get(key, |_| {
            let attributes = match program {
                Some(program) => {
                    let inputs = program.code.inputs().iter().copied();
                    declaration.attributes(inputs, &steps)
                }
                None => declaration.attributes(screen_inputs(), &steps),
            };
            Ok(InputLayout { attributes })
        })?;
        self.context.bound.layout = Some(layout);
        self.context.dirty |= Dirty::INPUT.and(Dirty::VERTICES);
        Ok(())
    }

    fn settle_streams(&mut self) {
        const _: () = assert!(STREAMS < VERTEX_BUFFERS);
        let bound = &mut self.context.bound;
        for (index, stream) in self.streams.iter().enumerate() {
            bound.vertices[index] = stream.buffer;
            if let Some(buffer) = stream.buffer {
                buffer.origin.followed_by(Dirty::VERTICES);
            }
            if bound.strides[index] != stream.stride {
                bound.strides[index] = stream.stride;
                self.context.dirty |= Dirty::INPUT;
            }
        }
        self.context.dirty |= Dirty::VERTICES;
    }

    fn take_rows(
        &mut self,
        stage: Stage,
        register: usize,
        count: usize,
    ) -> Result<&'static mut [Row], Error> {
        let device = self.context.device;
        let limits = &device.gpu.properties.limits;
        let alignment = limits.min_uniform_buffer_offset_alignment;
        let len = (count.max(1) * size_of::<Row>()) as u64;
        let slice = self.context.constants.take(device, len, alignment)?;
        let constants = Constants::Loose {
            address: slice.address,
            len,
        };
        self.context.bound.stages[stage as usize].constants[register] = Some(constants);
        self.context.dirty |= Dirty::constants(stage);
        Ok(unsafe { std::slice::from_raw_parts_mut(slice.mapped.cast(), count) })
    }

    fn write_rows(&mut self, stage: Stage, register: usize, rows: &[Row]) -> Result<(), Error> {
        self.take_rows(stage, register, rows.len())?
            .copy_from_slice(rows);
        Ok(())
    }

    fn write_numbers(&mut self, stage: Stage) -> Result<(), Error> {
        let (program, index) = match stage {
            Stage::Vertex => (self.vertex_code(), 0),
            _ => (self.pixel_program, 1),
        };
        let Some(program) = program else {
            return Ok(());
        };
        let count = program.code.constant_count() as usize;
        if count == 0 {
            return Ok(());
        }
        let rows = self.take_rows(stage, 0, count)?;
        rows.copy_from_slice(&self.numbers[index].rows[..count]);
        for (number, row) in program.code.definitions() {
            if let Some(place) = rows.get_mut(*number as usize) {
                *place = row.map(f32::from_bits);
            }
        }
        Ok(())
    }

    fn settle_constants(&mut self) -> Result<(), Error> {
        if self.changes.take(Changes::VERTEX_CONSTANTS) {
            self.write_numbers(Stage::Vertex)?;
        }
        if self.changes.take(Changes::PIXEL_CONSTANTS) {
            self.write_numbers(Stage::Pixel)?;
        }
        let is_transformed = self.declaration.is_some_and(Declaration::is_transformed);
        if self.changes.take(Changes::PLACEMENT) && is_transformed {
            self.write_rows(Stage::Vertex, 0, &self.place.back_from_screen())?;
        }
        if self.changes.take(Changes::VERTEX_ENVIRONMENT) {
            let switches = &self.numbers[0].switches;
            let rows = environment(&self.state, &self.place, &self.planes, switches);
            self.write_rows(Stage::Vertex, 1, &rows)?;
        }
        if self.changes.take(Changes::PIXEL_ENVIRONMENT) {
            let switches = &self.numbers[1].switches;
            let rows = environment(&self.state, &self.place, &self.planes, switches);
            self.write_rows(Stage::Pixel, 1, &rows)?;
        }
        Ok(())
    }

    fn settle(&mut self, kind: u32) -> Result<(), Error> {
        let has_points = kind == Primitives::POINTS;
        if self.has_points != has_points {
            self.has_points = has_points;
            if self.state.is_on(render::POINT_SPRITES) {
                self.changes.add(Changes::PIXEL_PROGRAM);
            }
        }
        if self.context.bound.topology != kind {
            self.context.bound.topology = kind;
            self.context.dirty |= Dirty::TOPOLOGY;
        }
        let submission = self.context.submission();
        if self.written != submission {
            self.written = submission;
            self.changes.add(Changes::CONSTANTS);
        }
        if self.changes == Changes::NONE {
            return Ok(());
        }
        if self.changes.take(Changes::TARGETS) {
            self.settle_targets();
        }
        if self.changes.take(Changes::VIEWPORT) {
            self.settle_viewport();
        }
        if self.changes.take(Changes::BLEND) {
            self.settle_blend()?;
        }
        if self.changes.take(Changes::DEPTH) {
            self.settle_depth()?;
        }
        if self.changes.take(Changes::RASTER) {
            self.settle_raster()?;
        }
        if self.changes.take(Changes::TEXTURES) {
            self.settle_textures()?;
        }
        self.settle_programs();
        if self.changes.take(Changes::INPUT) {
            self.settle_input()?;
        }
        if self.changes.take(Changes::STREAMS) {
            self.settle_streams();
        }
        if self.changes.take(Changes::INDICES) {
            self.context.bound.indices = self.indices;
            if let Some(indices) = self.indices {
                indices.origin.followed_by(Dirty::INDICES);
            }
            self.context.dirty |= Dirty::INDICES;
        }
        self.settle_constants()
    }

    pub(super) fn draw(&mut self, primitives: Primitives, first: u32) -> Result<(), Error> {
        self.settle(primitives.kind)?;
        let count = primitives.vertex_count();
        self.context.draw(Drawn::PLAIN, |raw, commands| unsafe {
            raw.cmd_draw(commands, count, 1, first, 0);
        })
    }

    pub(super) fn draw_indexed(
        &mut self,
        primitives: Primitives,
        first: u32,
        base: i32,
    ) -> Result<(), Error> {
        self.settle(primitives.kind)?;
        let count = primitives.vertex_count();
        let frequency = self.streams[0].frequency;
        let instances = if frequency & COUNTS_INSTANCES != 0 {
            frequency & !(COUNTS_INSTANCES | GIVES_INSTANCES)
        } else {
            1
        };
        self.context.draw(Drawn::INDEXED, |raw, commands| unsafe {
            raw.cmd_draw_indexed(commands, count, instances, first, base, 0);
        })
    }

    pub(super) fn draw_with(
        &mut self,
        streams: &[LooseStream],
        indices: Option<IndexBuffer>,
        draw: impl FnOnce(&mut Self) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let mut changes = Changes::NONE;
        let (own_streams, own_indices) = (self.streams, self.indices);
        for loose in streams {
            let stream = &mut self.streams[loose.index];
            if stream.stride != loose.stride {
                changes.add(Changes::INPUT);
            }
            stream.stride = loose.stride;
            stream.buffer = Some(VertexBuffer {
                origin: loose.origin,
                offset: 0,
            });
            changes.add(Changes::STREAMS);
        }
        if indices.is_some() {
            self.indices = indices;
            changes.add(Changes::INDICES);
        }
        self.changes.add(changes);
        let drawn = draw(self);
        self.streams = own_streams;
        self.indices = own_indices;
        self.changes.add(changes);
        drawn
    }

    pub(super) fn draw_moved(
        &mut self,
        offset: i64,
        draw: impl FnOnce(&mut Self) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let own = self.streams[0];
        if let Some(buffer) = &mut self.streams[0].buffer {
            buffer.offset = buffer.offset.wrapping_add_signed(offset);
        }
        self.changes.add(Changes::STREAMS);
        let drawn = draw(self);
        self.streams[0] = own;
        self.changes.add(Changes::STREAMS);
        drawn
    }

    pub(super) fn settle_for_clear(&mut self) {
        if self.changes.take(Changes::TARGETS) {
            self.settle_targets();
        }
    }

    pub(super) fn forget_program(&mut self, program: Program) {
        for shader in self.shaders.forget(&program.code) {
            self.context.forget_pipelines(&shader);
            for bindings in &mut self.context.bound.stages {
                if bindings
                    .shader
                    .is_some_and(|bound| std::ptr::eq(bound, &raw const *shader))
                {
                    bindings.shader = None;
                }
            }
            self.context.discard(Garbage::Shader(shader));
        }
        self.changes.add(Changes::PROGRAMS);
    }

    pub(super) fn forget_surface(&mut self, surface: &Surface) {
        let is_gone = |bound: &Surface| std::ptr::eq(bound, surface);
        for (slot, texture) in self.textures.iter_mut().enumerate() {
            if texture.is_some_and(is_gone) {
                *texture = None;
                self.changed_views.add(slot);
                self.changed_samplers.add(slot);
                self.changes.add(Changes::TEXTURES);
            }
        }
        for target in &mut self.targets {
            if target.is_some_and(|(bound, _)| is_gone(bound)) {
                *target = None;
                self.changes.add(Changes::TARGETS);
            }
        }
        if self.depth.is_some_and(is_gone) {
            self.depth = None;
            self.changes.add(Changes::TARGETS);
        }
        let is_gone = |origin: Origin| {
            let resource = origin.resource().map(std::ptr::from_ref);
            resource.is_some() && resource == surface.resource.map(std::ptr::from_ref)
        };
        for stream in &mut self.streams {
            if stream.buffer.is_some_and(|buffer| is_gone(buffer.origin)) {
                stream.buffer = None;
                self.changes.add(Changes::STREAMS);
            }
        }
        if self.indices.is_some_and(|indices| is_gone(indices.origin)) {
            self.indices = None;
            self.changes.add(Changes::INDICES);
        }
        self.settle_for_clear();
        if self.changes.take(Changes::TEXTURES) && self.settle_textures().is_err() {
            tracing::warn!("failed to bind samplers");
        }
        if self.changes.take(Changes::STREAMS) {
            self.settle_streams();
        }
        if self.changes.has(Changes::INDICES) {
            self.context.bound.indices = self.indices;
        }
    }
}
