use ash::vk;
use rikka_nt_abi::{NtStatus, Plain};
use rikka_nt_kernel::subsystem::{User, copy_in, copy_out};
use rikka_nt_shader::legacy::Code;
use smallvec::SmallVec;

use super::constants::Row;
use super::declaration::Declaration;
use super::device::{DeviceState, Loose, Owner, answer, unreadable};
use super::handle::{Handle, find, keep};
use super::pipeline::{LooseStream, Pipeline, Primitives, Stream};
use super::program::Program;
use super::result;
use super::state::{Changes, TARGETS, affected, affected_by_stage, color_of, render, slot_of};
use super::surface::{Request, Surface};
use crate::driver::area_of;
use crate::driver::fields::{Fields, write_pointer};
use crate::driver::immediate::bound::{IndexBuffer, Origin, VertexBuffer};
use crate::driver::immediate::context::{Clear, Garbage};
use crate::driver::immediate::query::Query;
use crate::driver::immediate::view::TargetView;
use crate::gpu::{Error, Upload};

pub(super) fn two(_owner: u64, _request: u64) -> u32 {
    result::OK
}

pub(super) fn three(_owner: u64, _request: u64, _more: u64) -> u32 {
    result::OK
}

pub(super) fn four(_owner: u64, _request: u64, _more: u64, _rest: u64) -> u32 {
    result::OK
}

pub(super) fn fixed(_owner: u64, _request: u64) -> u32 {
    tracing::warn!("the runtime wants a fixed function");
    result::OK
}

pub(super) fn fixed_with_data(owner: u64, request: u64, _data: u64) -> u32 {
    fixed(owner, request)
}

pub(super) fn refuse_two(_owner: u64, _request: u64) -> u32 {
    result::NOT_IMPLEMENTED
}

fn change<W>(owner: Owner, work: W) -> u32
where
    W: FnOnce(&mut Pipeline) -> Changes + Send + 'static,
{
    let Some(state) = owner.get() else {
        return result::INVALID_ARGUMENT;
    };
    state.post(move |pipeline| {
        let changes = work(pipeline);
        pipeline.changes.add(changes);
        Ok(())
    });
    result::OK
}

fn change_by<T, W>(owner: Owner, request: User<T>, work: W) -> u32
where
    T: Plain + Send + 'static,
    W: FnOnce(&mut Pipeline, T) -> Changes + Send + 'static,
{
    match request.read() {
        Ok(asked) => change(owner, move |pipeline| work(pipeline, asked)),
        Err(_) => result::INVALID_ARGUMENT,
    }
}

pub(super) fn set_render_state(owner: Owner, request: User<[u32; 2]>) -> u32 {
    change_by(owner, request, |pipeline, [state, value]| {
        let state = state as usize;
        match pipeline.state.render.get_mut(state) {
            Some(known) if *known != value => {
                *known = value;
                affected(state)
            }
            _ => Changes::NONE,
        }
    })
}

pub(super) fn set_stage_state(owner: Owner, request: User<[u32; 3]>) -> u32 {
    change_by(owner, request, |pipeline, [stage, state, value]| {
        let Some(slot) = slot_of(stage) else {
            return Changes::NONE;
        };
        match pipeline.state.stages[slot].get_mut(state as usize) {
            Some(known) if *known != value => {
                *known = value;
                affected_by_stage(state as usize)
            }
            _ => Changes::NONE,
        }
    })
}

pub(super) fn validate(_owner: u64, passes: User<u32>) -> u32 {
    result::of(passes.write(1))
}

pub(super) fn set_texture(owner: Owner, stage: u32, texture: Handle<Surface>) -> u32 {
    let texture = texture.get();
    change(owner, move |pipeline| {
        let Some(slot) = slot_of(stage) else {
            return Changes::NONE;
        };
        let before = std::mem::replace(&mut pipeline.textures[slot], texture);
        let look = |surface: Option<&Surface>| {
            surface.map(|surface| (surface.kind, surface.format.map(|format| format.compares())))
        };
        if look(before) == look(texture) {
            Changes::TEXTURES
        } else {
            Changes::TEXTURES.and(Changes::PROGRAMS)
        }
    })
}

pub(super) fn set_program<const STAGE: usize>(owner: Owner, program: Handle<Program>) -> u32 {
    let program = program.get();
    change(owner, move |pipeline| {
        if STAGE == 0 {
            pipeline.vertex_program = program;
            Changes::VERTEX_PROGRAM
                .and(Changes::INPUT)
                .and(Changes::VERTEX_ENVIRONMENT)
        } else {
            pipeline.pixel_program = program;
            Changes::PIXEL_PROGRAM
        }
    })
}

fn send_rows<T, W>(
    owner: Owner,
    asked: User<[u32; 2]>,
    values: User<T>,
    write: W,
) -> Result<(), NtStatus>
where
    T: Plain + Send + 'static,
    W: Fn(&mut Pipeline, usize, &[T]) + Copy + Send + 'static,
{
    fn send<const N: usize, T, W>(
        state: &DeviceState,
        first: u32,
        values: u64,
        write: W,
    ) -> Result<(), NtStatus>
    where
        T: Plain + Send + 'static,
        W: Fn(&mut Pipeline, usize, &[T]) + Copy + Send + 'static,
    {
        let mut rows = std::mem::MaybeUninit::<[T; N]>::zeroed();
        let bytes = unsafe {
            std::slice::from_raw_parts_mut(rows.as_mut_ptr().cast::<u8>(), size_of::<[T; N]>())
        };
        copy_in(values, bytes)?;
        let rows = unsafe { rows.assume_init() };
        state.post(move |pipeline| {
            write(pipeline, first as usize, &rows);
            Ok(())
        });
        Ok(())
    }

    let [mut first, mut left] = asked.read()?;
    let Some(state) = owner.get() else {
        return Ok(());
    };
    let mut at = values.address();
    while left > 0 {
        let count = match left {
            64.. => 64,
            16.. => 16,
            4.. => 4,
            _ => 1,
        };
        match count {
            64 => send::<64, T, W>(state, first, at, write)?,
            16 => send::<16, T, W>(state, first, at, write)?,
            4 => send::<4, T, W>(state, first, at, write)?,
            _ => send::<1, T, W>(state, first, at, write)?,
        }
        first += count;
        left -= count;
        at += u64::from(count) * size_of::<T>() as u64;
    }
    Ok(())
}

const CONSTANTS: [Changes; 2] = [Changes::VERTEX_CONSTANTS, Changes::PIXEL_CONSTANTS];
const ENVIRONMENTS: [Changes; 2] = [Changes::VERTEX_ENVIRONMENT, Changes::PIXEL_ENVIRONMENT];

pub(super) fn set_reals<const STAGE: usize>(
    owner: Owner,
    asked: User<[u32; 2]>,
    values: User<Row>,
) -> u32 {
    result::of(send_rows(owner, asked, values, |pipeline, first, rows| {
        let known = &mut pipeline.numbers[STAGE].rows;
        if let Some(known) = known.get_mut(first..first + rows.len()) {
            known.copy_from_slice(rows);
            pipeline.changes.add(CONSTANTS[STAGE]);
        }
    }))
}

pub(super) fn set_integers<const STAGE: usize>(
    owner: Owner,
    asked: User<[u32; 2]>,
    values: User<[u32; 4]>,
) -> u32 {
    result::of(send_rows(owner, asked, values, |pipeline, first, rows| {
        let known = &mut pipeline.numbers[STAGE].switches.integers;
        if let Some(known) = known.get_mut(first..first + rows.len()) {
            known.copy_from_slice(rows);
            pipeline.changes.add(ENVIRONMENTS[STAGE]);
        }
    }))
}

pub(super) fn set_conditions<const STAGE: usize>(
    owner: Owner,
    asked: User<[u32; 2]>,
    values: User<u32>,
) -> u32 {
    result::of(send_rows(
        owner,
        asked,
        values,
        |pipeline, first, values| {
            let known = &mut pipeline.numbers[STAGE].switches.conditions;
            for (index, value) in (first..u32::BITS as usize).zip(values) {
                *known = *known & !(1 << index) | u32::from(*value != 0) << index;
            }
            pipeline.changes.add(ENVIRONMENTS[STAGE]);
        },
    ))
}

pub(super) fn set_distances(owner: Owner, request: User<[f32; 2]>) -> u32 {
    change_by(owner, request, |pipeline, distances| {
        pipeline.has_perspective = distances != [1.0; 2];
        Changes::PIXEL_PROGRAM
    })
}

pub(super) fn set_viewport(owner: Owner, request: User<[u32; 4]>) -> u32 {
    change_by(owner, request, |pipeline, [x, y, width, height]| {
        pipeline.place.corner = [x as f32, y as f32];
        pipeline.place.size = [width as f32, height as f32];
        Changes::VIEWPORT
            .and(Changes::ENVIRONMENTS)
            .and(Changes::PLACEMENT)
    })
}

pub(super) fn set_depths(owner: Owner, request: User<[f32; 2]>) -> u32 {
    change_by(owner, request, |pipeline, depths| {
        pipeline.place.depths = depths;
        Changes::VIEWPORT.and(Changes::PLACEMENT)
    })
}

pub(super) fn set_scissors(owner: Owner, request: User<[i32; 4]>) -> u32 {
    change_by(owner, request, |pipeline, area| {
        pipeline.scissors = area_of(area);
        Changes::VIEWPORT
    })
}

pub(super) fn set_clip_plane(owner: Owner, request: User<[u32; 5]>) -> u32 {
    change_by(owner, request, |pipeline, [index, parts @ ..]| {
        match pipeline.planes.get_mut(index as usize) {
            Some(plane) => *plane = parts.map(f32::from_bits),
            None => return Changes::NONE,
        }
        Changes::VERTEX_ENVIRONMENT
    })
}

pub(super) fn information(_owner: u64, _which: u32, to: u64, len: u32) -> u32 {
    result::of(copy_out(to, &vec![0; len as usize]))
}

pub(super) fn flush(owner: Owner) -> u32 {
    if let Some(state) = owner.get() {
        state.post(|pipeline| pipeline.context.submit(&[], &[]).map(drop));
        state.recorder.hand_over();
    }
    result::OK
}

pub(super) fn create_resource(owner: Owner, request: u64) -> u32 {
    make_resource(owner, Request::read(request), true)
}

pub(super) fn open_resource(owner: Owner, request: u64) -> u32 {
    make_resource(owner, Request::read_open(request), false)
}

fn make_resource(owner: Owner, request: Result<Request, NtStatus>, is_new: bool) -> u32 {
    let (Some(state), Ok(asked)) = (owner.get(), request) else {
        return result::INVALID_ARGUMENT;
    };
    tracing::debug!(?asked, "resource of Direct3D 9");
    let surface = match Surface::new(state.device, &asked) {
        Ok(surface) => surface,
        Err(error) => return answer(Err(error)),
    };
    if let Some(resource) = surface
        .resource
        .filter(|resource| resource.image().is_some())
    {
        state.post(move |pipeline| {
            pipeline.context.welcome(resource, is_new);
            Ok(())
        });
    }
    if surface.is_program_buffer() {
        state.note_program_buffer();
    }
    let handle = keep(Box::new(surface));
    tracing::debug!(handle, "resource of Direct3D 9");
    result::of(write_pointer(asked.handle, handle))
}

pub(super) fn destroy_resource(owner: Owner, surface: Handle<Surface>) -> u32 {
    let Some(state) = owner.get() else {
        return result::INVALID_ARGUMENT;
    };
    if let Some(surface) = surface.get().filter(|surface| surface.memory.is_some()) {
        state.finish_reads(surface);
    }
    state.post(move |pipeline| {
        let Some(surface) = surface.take() else {
            return Ok(());
        };
        pipeline.forget_surface(&surface);
        pipeline.context.flush_clears()?;
        for garbage in surface.into_garbage() {
            pipeline.context.discard(garbage);
        }
        Ok(())
    });
    result::OK
}

pub(super) fn create_program(_owner: Owner, request: u64, code: u64) -> u32 {
    let mut asked = Fields::new(request);
    let mut read = || {
        const LONGEST: u32 = 1 << 24;
        let len = asked.word()?;
        let mut words = vec![0u32; len.min(LONGEST) as usize / 4];
        let bytes =
            unsafe { std::slice::from_raw_parts_mut(words.as_mut_ptr().cast(), words.len() * 4) };
        copy_in(code, bytes)?;
        Ok::<_, NtStatus>(words)
    };
    let Ok(words) = read() else {
        return result::INVALID_ARGUMENT;
    };
    match Code::read(&words) {
        Ok(code) => {
            let program = Program::new(code);
            result::of(write_pointer(asked.skip_pointer(), keep(Box::new(program))))
        }
        Err(error) => answer(Err(error.into())),
    }
}

pub(super) fn delete_program(owner: Owner, program: Handle<Program>) -> u32 {
    let Some(state) = owner.get() else {
        return result::INVALID_ARGUMENT;
    };
    state.post(move |pipeline| {
        let Some(program) = program.take() else {
            return Ok(());
        };
        let is_it = |bound: &Program| bound.number == program.number;
        if pipeline.vertex_program.is_some_and(is_it) {
            pipeline.vertex_program = None;
        }
        if pipeline.pixel_program.is_some_and(is_it) {
            pipeline.pixel_program = None;
        }
        pipeline.forget_program(*program);
        Ok(())
    });
    result::OK
}

pub(super) fn create_declaration(_owner: Owner, request: u64, elements: User<u64>) -> u32 {
    let done = || {
        let mut asked = Fields::new(request);
        let count = asked.word()?;
        let declaration = Declaration::read(elements, count)?;
        write_pointer(asked.skip_pointer(), keep(Box::new(declaration)))
    };
    result::of(done())
}

pub(super) fn delete_declaration(owner: Owner, declaration: Handle<Declaration>) -> u32 {
    let Some(state) = owner.get() else {
        return result::INVALID_ARGUMENT;
    };
    state.post(move |pipeline| {
        let Some(declaration) = declaration.take() else {
            return Ok(());
        };
        let is_it = |bound: &Declaration| bound.number == declaration.number;
        if pipeline.declaration.is_some_and(is_it) {
            pipeline.declaration = None;
        }
        Ok(())
    });
    result::OK
}

pub(super) fn set_declaration(owner: Owner, declaration: Handle<Declaration>) -> u32 {
    let declaration = declaration.get();
    change(owner, move |pipeline| {
        let before = std::mem::replace(&mut pipeline.declaration, declaration);
        let is_fixed = |declaration: Option<&Declaration>| {
            declaration.is_some_and(Declaration::is_transformed)
        };
        let changes = Changes::INPUT;
        let keeps_program =
            pipeline.vertex_program.is_some() && !is_fixed(before) && !is_fixed(declaration);
        if keeps_program {
            changes
        } else {
            changes
                .and(Changes::VERTEX_PROGRAM)
                .and(Changes::RASTER)
                .and(Changes::VERTEX_ENVIRONMENT)
        }
    })
}

pub(super) fn set_stream(owner: Owner, request: u64) -> u32 {
    let read = || {
        let mut asked = Fields::new(request);
        let index = asked.word()?;
        let buffer = asked.pointer()?;
        let [offset, stride] = asked.words()?;
        Ok::<_, NtStatus>((index as usize, buffer, offset, stride))
    };
    let (Some(state), Ok((index, buffer, offset, stride))) = (owner.get(), read()) else {
        return result::INVALID_ARGUMENT;
    };
    let buffer = find::<Surface>(buffer);
    if !state.recorder.is_within() {
        let memory = buffer.and_then(Surface::program_memory);
        let memory = memory.map(|memory| (memory + u64::from(offset), stride));
        if let Some(stream) = state.loose.lock().streams.get_mut(index) {
            *stream = memory;
        }
    }
    let resource = buffer.and_then(|buffer| buffer.resource);
    change(owner, move |pipeline| {
        let Some(stream) = pipeline.streams.get_mut(index) else {
            return Changes::NONE;
        };
        let has_new_stride = stream.stride != stride;
        *stream = Stream {
            buffer: resource.map(|resource| VertexBuffer {
                origin: Origin::Resource(resource),
                offset: offset.into(),
            }),
            stride,
            frequency: stream.frequency,
        };
        if has_new_stride {
            Changes::STREAMS.and(Changes::INPUT)
        } else {
            Changes::STREAMS
        }
    })
}

pub(super) fn set_frequency(owner: Owner, request: User<[u32; 2]>) -> u32 {
    change_by(
        owner,
        request,
        |pipeline, [index, frequency]| match pipeline.streams.get_mut(index as usize) {
            Some(stream) if stream.frequency != frequency => {
                stream.frequency = frequency;
                Changes::INPUT
            }
            _ => Changes::NONE,
        },
    )
}

pub(super) fn set_loose_stream(owner: Owner, request: User<[u32; 2]>, data: u64) -> u32 {
    let (Some(state), Ok([index, stride])) = (owner.get(), request.read()) else {
        return result::INVALID_ARGUMENT;
    };
    if let Some(stream) = state.loose.lock().streams.get_mut(index as usize) {
        *stream = Some((data, stride));
    }
    state.allow_waiting();
    result::OK
}

pub(super) fn set_indices(owner: Owner, request: u64) -> u32 {
    let read = || {
        let mut asked = Fields::new(request);
        Ok::<_, NtStatus>((asked.pointer()?, asked.word()?))
    };
    let (Some(state), Ok((buffer, index_len))) = (owner.get(), read()) else {
        return result::INVALID_ARGUMENT;
    };
    let buffer = find::<Surface>(buffer);
    if !state.recorder.is_within() {
        let memory = buffer.and_then(Surface::program_memory);
        state.loose.lock().indices = memory.map(|memory| (memory, index_len));
    }
    let resource = buffer.and_then(|buffer| buffer.resource);
    change(owner, move |pipeline| {
        pipeline.indices = resource.map(|resource| IndexBuffer {
            origin: Origin::Resource(resource),
            offset: 0,
            kind: index_kind(index_len),
        });
        Changes::INDICES
    })
}

fn index_len_of(kind: vk::IndexType) -> u32 {
    if kind == vk::IndexType::UINT32 { 4 } else { 2 }
}

fn index_kind(len: u32) -> vk::IndexType {
    if len == 4 {
        vk::IndexType::UINT32
    } else {
        vk::IndexType::UINT16
    }
}

pub(super) fn set_loose_indices(owner: Owner, len: u32, data: u64) -> u32 {
    if let Some(state) = owner.get() {
        state.loose.lock().indices = Some((data, len));
        state.allow_waiting();
    }
    result::OK
}

struct Taken {
    upload: Upload,
    len: u64,
}

impl Taken {
    fn new(state: &DeviceState, from: u64, len: u64) -> Result<Self, Error> {
        let upload = state.uploads.lock().take(state.device, len.max(4))?;
        let to = unsafe { std::slice::from_raw_parts_mut(upload.slice.mapped, len as usize) };
        copy_in(from, to).map_err(unreadable)?;
        Ok(Self { upload, len })
    }

    fn origin(&self, pipeline: &Pipeline) -> Origin {
        self.upload.use_in(pipeline.context.submission());
        Origin::Loose {
            buffer: self.upload.slice.buffer,
            offset: self.upload.slice.offset,
            len: self.len,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Indexed {
    primitives: Primitives,
    base: i32,
    least: u32,
    vertex_count: u32,
    first: u32,
}

type TakenStreams = SmallVec<[(usize, Taken, u32); 1]>;

impl DeviceState {
    fn take_vertices(&self, loose: &Loose, first: i64, count: u32) -> Result<TakenStreams, Error> {
        let mut taken = TakenStreams::new();
        for (index, stream) in loose.streams.iter().enumerate() {
            let Some((data, stride)) = *stream else {
                continue;
            };
            let start = data.wrapping_add_signed(first * i64::from(stride));
            let len = u64::from(count) * u64::from(stride);
            taken.push((index, Taken::new(self, start, len)?, stride));
        }
        Ok(taken)
    }

    fn draw(&self, loose: &Loose, primitives: Primitives, first: u32) -> Result<(), Error> {
        if !loose.has_vertices() {
            self.post(move |pipeline| pipeline.draw(primitives, first));
            return Ok(());
        }
        let taken = self.take_vertices(loose, first.into(), primitives.vertex_count())?;
        self.post(move |pipeline| {
            let streams = origins(&taken, pipeline);
            pipeline.draw_with(&streams, None, |pipeline| pipeline.draw(primitives, 0))
        });
        Ok(())
    }

    fn draw_indexed(&self, loose: &Loose, asked: Indexed) -> Result<(), Error> {
        let Indexed {
            primitives,
            base,
            least,
            vertex_count,
            first,
        } = asked;
        let indices = loose
            .indices
            .map(|(data, len)| {
                let start = data + u64::from(first) * u64::from(len);
                let bytes = u64::from(primitives.vertex_count()) * u64::from(len);
                Ok::<_, Error>((Taken::new(self, start, bytes)?, index_kind(len)))
            })
            .transpose()?;
        let start = i64::from(base) + i64::from(least);
        let taken = self.take_vertices(loose, start, vertex_count)?;
        if indices.is_none() && taken.is_empty() {
            self.post(move |pipeline| pipeline.draw_indexed(primitives, first, base));
            return Ok(());
        }
        let own_first = if indices.is_some() { 0 } else { first };
        let own_base = if taken.is_empty() {
            base
        } else {
            -(least as i32)
        };
        self.post(move |pipeline| {
            let streams = origins(&taken, pipeline);
            let indices = indices.as_ref().map(|(taken, kind)| IndexBuffer {
                origin: taken.origin(pipeline),
                offset: 0,
                kind: *kind,
            });
            pipeline.draw_with(&streams, indices, |pipeline| {
                pipeline.draw_indexed(primitives, own_first, own_base)
            })
        });
        Ok(())
    }
}

fn origins(taken: &TakenStreams, pipeline: &Pipeline) -> SmallVec<[LooseStream; 1]> {
    let origin = |(index, taken, stride): &(usize, Taken, u32)| LooseStream {
        index: *index,
        origin: taken.origin(pipeline),
        stride: *stride,
    };
    taken.iter().map(origin).collect()
}

pub(super) fn draw(owner: Owner, request: User<[u32; 3]>, _flags: u64) -> u32 {
    let (Some(state), Ok([kind, first, count])) = (owner.get(), request.read()) else {
        return result::INVALID_ARGUMENT;
    };
    let loose = *state.loose.lock();
    answer(state.draw(&loose, Primitives { kind, count }, first))
}

pub(super) fn draw_indexed(owner: Owner, request: User<[u32; 6]>) -> u32 {
    let (Some(state), Ok(asked)) = (owner.get(), request.read()) else {
        return result::INVALID_ARGUMENT;
    };
    let [kind, base, least, vertex_count, first, count] = asked;
    let loose = *state.loose.lock();
    let asked = Indexed {
        primitives: Primitives { kind, count },
        base: base as i32,
        least,
        vertex_count,
        first,
    };
    answer(state.draw_indexed(&loose, asked))
}

pub(super) fn draw_from(owner: Owner, request: User<[u32; 3]>) -> u32 {
    let (Some(state), Ok([kind, offset, count])) = (owner.get(), request.read()) else {
        return result::INVALID_ARGUMENT;
    };
    let mut loose = *state.loose.lock();
    let primitives = Primitives { kind, count };
    if let Some((data, _)) = &mut loose.streams[0] {
        *data += u64::from(offset);
        return answer(state.draw(&loose, primitives, 0));
    }
    state.post(move |pipeline| {
        pipeline.draw_moved(offset.into(), |pipeline| pipeline.draw(primitives, 0))
    });
    result::OK
}

pub(super) fn draw_indexed_from(
    owner: Owner,
    request: User<[u32; 6]>,
    index_len: u32,
    indices: u64,
    _flags: u64,
) -> u32 {
    let (Some(state), Ok(asked)) = (owner.get(), request.read()) else {
        return result::INVALID_ARGUMENT;
    };
    let [kind, base, least, vertex_count, first, count] = asked;
    let mut loose = *state.loose.lock();
    let index_len = match index_len {
        0 => {
            let bound = state.recorder.settled().indices;
            bound.map_or(1, |bound| index_len_of(bound.kind))
        }
        len => len,
    };
    if indices != 0 {
        loose.indices = Some((indices, index_len));
    }
    let base = i64::from(base as i32);
    let asked = Indexed {
        primitives: Primitives { kind, count },
        base: 0,
        least,
        vertex_count,
        first: first / index_len,
    };
    if let Some((data, _)) = &mut loose.streams[0] {
        *data = data.wrapping_add_signed(base);
        return answer(state.draw_indexed(&loose, asked));
    }
    let Indexed {
        primitives, first, ..
    } = asked;
    let Some((data, len)) = loose.indices else {
        state.post(move |pipeline| {
            pipeline.draw_moved(base, |pipeline| pipeline.draw_indexed(primitives, first, 0))
        });
        return result::OK;
    };
    let start = data + u64::from(first) * u64::from(len);
    let bytes = u64::from(primitives.vertex_count()) * u64::from(len);
    let done = Taken::new(state, start, bytes).map(|taken| {
        state.post(move |pipeline| {
            let indices = IndexBuffer {
                origin: taken.origin(pipeline),
                offset: 0,
                kind: index_kind(len),
            };
            pipeline.draw_with(&[], Some(indices), |pipeline| {
                pipeline.draw_moved(base, |pipeline| pipeline.draw_indexed(primitives, 0, 0))
            })
        });
    });
    answer(done)
}

pub(super) fn set_target(owner: Owner, request: u64) -> u32 {
    let read = || {
        let mut asked = Fields::new(request);
        let index = asked.word()?;
        Ok::<_, NtStatus>((index as usize, asked.pointer()?, asked.word()?))
    };
    let Ok((index, target, part)) = read() else {
        return result::INVALID_ARGUMENT;
    };
    tracing::debug!(index, target, part, "target");
    let target = find::<Surface>(target);
    if let Some(target) = target {
        target.change();
    }
    change(owner, move |pipeline| {
        if index < TARGETS {
            pipeline.targets[index] = target.map(|target| (target, part));
        }
        Changes::TARGETS.and(Changes::BLEND)
    })
}

pub(super) fn set_depth_target(owner: Owner, request: u64) -> u32 {
    let Ok(target) = Fields::new(request).pointer() else {
        return result::INVALID_ARGUMENT;
    };
    let target = find::<Surface>(target);
    change(owner, move |pipeline| {
        pipeline.depth = target;
        Changes::TARGETS.and(Changes::RASTER)
    })
}

pub(super) fn clear(
    owner: Owner,
    request: User<[u32; 4]>,
    count: u32,
    areas: User<[i32; 4]>,
) -> u32 {
    const MOST_AREAS: u32 = 1 << 16;
    let (Some(state), Ok([flags, color, depth, stencil])) = (owner.get(), request.read()) else {
        return result::INVALID_ARGUMENT;
    };
    let areas: Vec<vk::Rect2D> = (0..count.min(MOST_AREAS) as usize)
        .filter_map(|index| areas.given()?.at(index).read().ok())
        .map(area_of)
        .collect();
    let what = Cleared {
        flags,
        color: color_of(color),
        depth: f32::from_bits(depth),
        stencil,
    };
    state.post(move |pipeline| pipeline.clear(what, &areas));
    result::OK
}

#[derive(Clone, Copy, Debug)]
struct Cleared {
    flags: u32,
    color: [f32; 4],
    depth: f32,
    stencil: u32,
}

fn common(a: vk::Rect2D, b: vk::Rect2D) -> Option<vk::Rect2D> {
    let left = a.offset.x.max(b.offset.x);
    let top = a.offset.y.max(b.offset.y);
    let end = |area: vk::Rect2D| {
        (
            area.offset.x.saturating_add_unsigned(area.extent.width),
            area.offset.y.saturating_add_unsigned(area.extent.height),
        )
    };
    let ((right, bottom), (other_right, other_bottom)) = (end(a), end(b));
    let width = right.min(other_right) - left;
    let height = bottom.min(other_bottom) - top;
    (width > 0 && height > 0).then_some(vk::Rect2D {
        offset: vk::Offset2D { x: left, y: top },
        extent: vk::Extent2D {
            width: width as u32,
            height: height as u32,
        },
    })
}

impl Pipeline {
    fn clear(&mut self, what: Cleared, areas: &[vk::Rect2D]) -> Result<(), Error> {
        const COLOR: u32 = 1;
        const DEPTH: u32 = 2;
        const STENCIL: u32 = 4;
        self.settle_for_clear();
        let [x, y] = self.place.corner.map(|side| side as i32);
        let [width, height] = self.place.size.map(|side| side as u32);
        let mut within = Some(vk::Rect2D {
            offset: vk::Offset2D { x, y },
            extent: vk::Extent2D { width, height },
        });
        if self.state.is_on(render::SCISSORS) {
            within = within.and_then(|area| common(area, self.scissors));
        }
        let Some(within) = within else {
            return Ok(());
        };
        let one = [within];
        let areas = if areas.is_empty() { &one } else { areas };
        let (targets, depth) = (self.context.bound.targets, self.context.bound.depth);
        let mut fill = |target: &'static TargetView, value, aspects| {
            let whole = vk::Rect2D::from(target.extent);
            let areas: Vec<_> = areas
                .iter()
                .filter_map(|area| common(common(*area, within)?, whole))
                .collect();
            let clear = Clear {
                target,
                value,
                aspects,
            };
            if areas.contains(&whole) {
                self.context.clear_target(clear)
            } else if areas.is_empty() {
                Ok(())
            } else {
                self.context.clear_parts(clear, &areas)
            }
        };
        if what.flags & COLOR != 0 {
            for target in targets.into_iter().flatten() {
                let color = target.numbers.clear_color(what.color);
                let value = vk::ClearValue { color };
                fill(target, value, vk::ImageAspectFlags::COLOR)?;
            }
        }
        let mut aspects = vk::ImageAspectFlags::empty();
        if what.flags & DEPTH != 0 {
            aspects |= vk::ImageAspectFlags::DEPTH;
        }
        if what.flags & STENCIL != 0 {
            aspects |= vk::ImageAspectFlags::STENCIL;
        }
        if let Some(target) = depth {
            let aspects = aspects & target.aspects;
            let depth_stencil = vk::ClearDepthStencilValue {
                depth: what.depth.clamp(0.0, 1.0),
                stencil: what.stencil & 0xff,
            };
            if !aspects.is_empty() {
                fill(target, vk::ClearValue { depth_stencil }, aspects)?;
            }
        }
        Ok(())
    }
}

#[derive(Debug)]
pub(super) struct Question(Option<&'static Query>);

pub(super) fn create_query(owner: Owner, request: u64) -> u32 {
    const OCCLUSION: u32 = 9;
    const TIMESTAMP: u32 = 10;
    const COMPARABLE: u32 = 11;
    const FREQUENCY: u32 = 12;
    let mut asked = Fields::new(request);
    let (Some(state), Ok(kind)) = (owner.get(), asked.word()) else {
        return result::INVALID_ARGUMENT;
    };
    let number = match kind {
        OCCLUSION => 1,
        TIMESTAMP => 2,
        FREQUENCY => 3,
        _ => 0,
    };
    let query = if kind == COMPARABLE {
        None
    } else {
        match Query::new(state.device, number) {
            Ok(query) => Some(&*Box::leak(Box::new(query))),
            Err(error) => return answer(Err(error)),
        }
    };
    let question = Box::new(Question(query));
    result::of(write_pointer(asked.skip_pointer(), keep(question)))
}

pub(super) fn destroy_query(owner: Owner, question: Handle<Question>) -> u32 {
    let Some(state) = owner.get() else {
        return result::INVALID_ARGUMENT;
    };
    state.post(move |pipeline| {
        if let Some(Question(Some(query))) = question.take().map(|question| *question) {
            let context = &mut pipeline.context;
            context.deactivate(query);
            let query = unsafe { Box::from_raw(std::ptr::from_ref(query).cast_mut()) };
            context.discard(Garbage::Query(query));
        }
        Ok(())
    });
    result::OK
}

pub(super) fn issue_query(owner: Owner, request: u64) -> u32 {
    const BEGINS: u32 = 1;
    const ENDS: u32 = 2;
    let read = || {
        let mut asked = Fields::new(request);
        Ok::<_, NtStatus>((asked.pointer()?, asked.word()?))
    };
    let (Some(state), Ok((question, flags))) = (owner.get(), read()) else {
        return result::INVALID_ARGUMENT;
    };
    let Some(query) = find::<Question>(question).and_then(|question| question.0) else {
        return result::OK;
    };
    if flags & BEGINS != 0 {
        state.post(move |pipeline| {
            query.begin(&mut pipeline.context);
            Ok(())
        });
    }
    if flags & ENDS != 0 {
        query.note_end();
        state.post(move |pipeline| query.end(&mut pipeline.context));
    }
    result::OK
}

pub(super) fn query_data(owner: Owner, request: u64) -> u32 {
    const NOT_YET: u32 = 1;
    let read = || {
        let mut asked = Fields::new(request);
        Ok::<_, NtStatus>((asked.pointer()?, asked.pointer()?))
    };
    let (Some(state), Ok((question, to))) = (owner.get(), read()) else {
        return result::INVALID_ARGUMENT;
    };
    let Some(question) = find::<Question>(question) else {
        return result::INVALID_ARGUMENT;
    };
    let Some(query) = question.0 else {
        return result::of(User::<u32>::new(to).write(0));
    };
    match query.answer(state.device, state.recorder.timeline()) {
        Ok(Some(bytes)) => {
            let bytes = &bytes[..bytes.len().min(query.legacy_len())];
            result::of(copy_out(to, bytes))
        }
        Ok(None) => {
            if query.needs_flush() {
                flush(owner);
            }
            NOT_YET
        }
        Err(error) => answer(Err(error)),
    }
}
