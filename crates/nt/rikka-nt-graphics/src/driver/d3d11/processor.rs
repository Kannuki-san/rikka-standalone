use ash::vk;
use rikka_nt_abi::Guid;
use rikka_nt_kernel::subsystem::{Argument as _, Long, User};
use rikka_nt_video::{Conversion, Depth, Light, Placement, Space, Tuning, Turn};
use rikka_sync::Mutex;

use super::calls::{Owner, make, post, resource_of, throw_away};
use super::result;
use crate::driver::area_of;
use crate::driver::fields::{Address, Request, requests};
use crate::driver::immediate::bound::Dirty;
use crate::driver::immediate::context::Garbage;
use crate::driver::immediate::hazards::{Phase, Use};
use crate::driver::immediate::resource::Resource;
use crate::driver::slot::Slot;
use crate::gpu::{Device, Error};
use crate::video::{
    Background, Blend, FILTERS, Format, LEVELS, Layer, Processor, Side, screen_light, tuning,
};

requests! {
    CreateInputView {
        resource: Address,
        kinds: Address,
        letters: u32,
        level: u32,
        layer: u32,
        layer_count: u32,
    }
    CreateOutputView {
        resource: Address,
        kinds: Address,
        level: u32,
        layer: u32,
        layer_count: u32,
    }
    GivenStream {
        is_enabled: u32,
        output_index: u32,
        input_index: u32,
        past_count: u32,
        future_count: u32,
        past: Address,
        input: Address,
        future: Address,
        past_right: Address,
        input_right: Address,
        future_right: Address,
    }
}

const MOST_STREAMS: usize = 16;

#[derive(Clone, Copy, Debug)]
enum Told {
    Flags(u32),
    Number(u32),
}

impl Told {
    fn space(self, format: Format) -> Space {
        match self {
            Self::Flags(flags) => Space::from_flags(flags, format.is_yuv()),
            Self::Number(number) => Space::from_number(number)
                .unwrap_or_default()
                .fitting(format.is_yuv()),
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Stream {
    fields: u32,
    space: Told,
    source: Option<[i32; 4]>,
    target: Option<[i32; 4]>,
    opacity: Option<f32>,
    key: Option<[f32; 2]>,
    turn: Turn,
    mirrors: [bool; 2],
    filters: [Option<i32>; FILTERS],
    peak: Option<f32>,
}

#[derive(Clone, Copy, Debug)]
struct State {
    target: Option<[i32; 4]>,
    background: ([f32; 4], bool),
    space: Told,
    alpha_mode: u32,
    streams: [Stream; MOST_STREAMS],
}

impl Default for State {
    fn default() -> Self {
        const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
        let stream = Stream {
            fields: 0,
            space: Told::Flags(0),
            source: None,
            target: None,
            opacity: None,
            key: None,
            turn: Turn::None,
            mirrors: [false; 2],
            filters: [None; FILTERS],
            peak: None,
        };
        Self {
            target: None,
            background: (BLACK, false),
            space: Told::Flags(0),
            alpha_mode: 0,
            streams: [stream; MOST_STREAMS],
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct ProcessorState(Mutex<State>);

#[derive(Debug)]
pub(super) struct PictureView {
    resource: &'static Resource,
    side: Box<Side>,
}

type ProcessorSlot = Slot<ProcessorState>;

fn view(
    device: &Device,
    resource: u64,
    (level, layer): (u32, u32),
    usage: vk::ImageUsageFlags,
) -> Result<PictureView, Error> {
    const UNKNOWN: Error = Error::Call(vk::Result::ERROR_FORMAT_NOT_SUPPORTED);
    let resource = resource_of(resource)?;
    let texture = resource.texture().ok_or(UNKNOWN)?;
    let image = resource.image().ok_or(UNKNOWN)?;
    let format = Format::from_number(texture.number).ok_or(UNKNOWN)?;
    let size = texture.size(level);
    let side = Side::new(device, image, format, size, (level, layer), usage)?;
    Ok(PictureView {
        resource,
        side: Box::new(side),
    })
}

pub(super) fn create_input_view(
    owner: Owner,
    request: Request<CreateInputView>,
    slot: Slot<PictureView>,
    _runtime: u64,
) -> u32 {
    make(owner, slot, |device| {
        let asked = request.read()?;
        let place = (asked.level, asked.layer);
        view(
            device,
            asked.resource.0,
            place,
            vk::ImageUsageFlags::SAMPLED,
        )
    });
    made(slot)
}

pub(super) fn create_output_view(
    owner: Owner,
    request: Request<CreateOutputView>,
    slot: Slot<PictureView>,
    _runtime: u64,
) -> u32 {
    make(owner, slot, |device| {
        let asked = request.read()?;
        let place = (asked.level, asked.layer);
        let usage = vk::ImageUsageFlags::COLOR_ATTACHMENT;
        view(device, asked.resource.0, place, usage)
    });
    made(slot)
}

pub(super) fn made<T: 'static>(slot: Slot<T>) -> u32 {
    if slot.get().is_some() {
        result::OK
    } else {
        result::FAILED
    }
}

pub(super) fn destroy_view(owner: Owner, slot: Slot<PictureView>) {
    throw_away(owner, slot, |view| Garbage::Picture(view.side));
}

pub(super) fn create_kinds(_owner: Owner, _request: u64, slot: Slot<()>, _runtime: u64) -> u32 {
    result::of(slot.put(None))
}

pub(super) fn destroy_kinds(_owner: Owner, _slot: u64) {}

pub(super) fn check_format(_owner: Owner, _kinds: u64, format: u32, to: User<u32>) {
    const TAKES_AND_MAKES: u32 = 3;
    let is_known = Format::from_number(format).is_some();
    let _ = to.write(if is_known { TAKES_AND_MAKES } else { 0 });
}

pub(super) fn capabilities(_owner: Owner, _kinds: u64, to: User<u32>) {
    const OF_DEVICE: u32 = 0x4 | 0x8 | 0x10;
    const FEATURES: u32 = 0x1 | 0x4 | 0x40 | 0x80 | 0x200 | 0x400 | 0x800;
    const ALL_FILTERS: u32 = 0xf;
    const OF_RGB: u32 = 0x7;
    const ONE_WAY: u32 = 1;
    let streams = MOST_STREAMS as u32;
    let _ = to.write_all(&[
        OF_DEVICE,
        FEATURES,
        ALL_FILTERS,
        OF_RGB,
        0,
        0,
        ONE_WAY,
        streams,
        streams,
    ]);
}

pub(super) fn rate_capabilities(_owner: Owner, _kinds: u64, _index: u32, to: User<u32>) {
    const FIELD_BY_FIELD: u32 = 0x2;
    let _ = to.write_all(&[0, 0, FIELD_BY_FIELD, 0, 0]);
}

pub(super) fn filter_range(_owner: Owner, _kinds: u64, filter: u32, to: User<u32>) {
    let numbers = LEVELS.get(filter as usize).map(|levels| {
        let [least, most, usual] =
            [levels.least, levels.most, levels.usual].map(i32::cast_unsigned);
        [least, most, usual, levels.step.to_bits()]
    });
    let _ = to.write_all(&numbers.unwrap_or_default());
}

pub(super) fn create(owner: Owner, _request: u64, slot: ProcessorSlot, _runtime: u64) -> u32 {
    make(owner, slot, |_| Ok(ProcessorState::default()));
    made(slot)
}

pub(super) fn destroy(_owner: Owner, slot: ProcessorSlot) {
    drop(slot.take());
}

fn change(slot: ProcessorSlot, change: impl FnOnce(&mut State)) {
    if let Some(processor) = slot.get() {
        change(&mut processor.0.lock());
    }
}

fn change_stream(slot: ProcessorSlot, index: u32, how: impl FnOnce(&mut Stream)) {
    change(slot, |state| {
        if let Some(stream) = state.streams.get_mut(index as usize) {
            how(stream);
        }
    });
}

fn read_area(is_set: u32, area: User<[i32; 4]>) -> Option<[i32; 4]> {
    (is_set != 0).then(|| area.read().ok()).flatten()
}

pub(super) fn set_target(_owner: Owner, slot: ProcessorSlot, is_set: u32, area: User<[i32; 4]>) {
    change(slot, |state| state.target = read_area(is_set, area));
}

pub(super) fn set_background(
    _owner: Owner,
    slot: ProcessorSlot,
    is_yuv: u32,
    color: User<[u32; 4]>,
) {
    if let Ok(color) = color.read() {
        change(slot, |state| {
            state.background = (color.map(f32::from_bits), is_yuv != 0);
        });
    }
}

pub(super) fn set_space(_owner: Owner, slot: ProcessorSlot, flags: User<u32>) {
    if let Ok(flags) = flags.read() {
        change(slot, |state| state.space = Told::Flags(flags));
    }
}

pub(super) fn set_space_number(_owner: Owner, slot: ProcessorSlot, number: u32) {
    change(slot, |state| state.space = Told::Number(number));
}

pub(super) fn set_alpha_mode(_owner: Owner, slot: ProcessorSlot, mode: u32, _stream: u32) {
    change(slot, |state| state.alpha_mode = mode);
}

pub(super) fn set_fields(_owner: Owner, slot: ProcessorSlot, stream: u32, fields: u32) {
    change_stream(slot, stream, |stream| stream.fields = fields);
}

pub(super) fn set_stream_space(_owner: Owner, slot: ProcessorSlot, stream: u32, flags: User<u32>) {
    if let Ok(flags) = flags.read() {
        change_stream(slot, stream, |stream| stream.space = Told::Flags(flags));
    }
}

pub(super) fn set_stream_space_number(
    _owner: Owner,
    slot: ProcessorSlot,
    stream: u32,
    number: u32,
) {
    change_stream(slot, stream, |stream| stream.space = Told::Number(number));
}

pub(super) fn set_stream_source(
    _owner: Owner,
    slot: ProcessorSlot,
    stream: u32,
    is_set: u32,
    area: User<[i32; 4]>,
) {
    change_stream(slot, stream, |stream| {
        stream.source = read_area(is_set, area);
    });
}

pub(super) fn set_stream_target(
    _owner: Owner,
    slot: ProcessorSlot,
    stream: u32,
    is_set: u32,
    area: User<[i32; 4]>,
) {
    change_stream(slot, stream, |stream| {
        stream.target = read_area(is_set, area);
    });
}

pub(super) fn set_stream_opacity(
    _owner: Owner,
    slot: ProcessorSlot,
    stream: u32,
    is_set: u32,
    opacity: u32,
) {
    change_stream(slot, stream, |stream| {
        stream.opacity = (is_set != 0).then_some(f32::from_bits(opacity));
    });
}

pub(super) fn set_stream_key(
    _owner: Owner,
    slot: ProcessorSlot,
    stream: u32,
    is_set: u32,
    low: u32,
    high: u32,
) {
    change_stream(slot, stream, |stream| {
        stream.key = (is_set != 0).then_some([low, high].map(f32::from_bits));
    });
}

pub(super) fn set_stream_filter(
    _owner: Owner,
    slot: ProcessorSlot,
    stream: u32,
    filter: u32,
    is_set: u32,
    level: u32,
) {
    change_stream(slot, stream, |stream| {
        if let Some(filter) = stream.filters.get_mut(filter as usize) {
            *filter = (is_set != 0).then_some(level.cast_signed());
        }
    });
}

pub(super) fn set_stream_turn(
    _owner: Owner,
    slot: ProcessorSlot,
    stream: u32,
    is_set: u32,
    turn: u32,
) {
    let turn = if is_set == 0 { 0 } else { turn };
    change_stream(slot, stream, |stream| stream.turn = Turn::from_number(turn));
}

pub(super) fn set_stream_mirrors(
    _owner: Owner,
    slot: ProcessorSlot,
    stream: u32,
    is_set: u32,
    across: u32,
    down: u32,
) {
    let mirrors = [across, down].map(|mirror| is_set != 0 && mirror != 0);
    change_stream(slot, stream, |stream| stream.mirrors = mirrors);
}

const HDR10: u32 = 1;

fn told_peak(kind: u32, len: u32, data: User<u8>) -> Option<f32> {
    const BRIGHTEST_AT: usize = 16;
    const LEN: u32 = 28;
    if kind != HDR10 || len < LEN {
        return None;
    }
    let [brightest, _, contents] = data
        .byte_offset(BRIGHTEST_AT)
        .cast::<[u32; 3]>()
        .read()
        .ok()?;
    let of_contents = contents & 0xffff;
    let peak = if of_contents > 0 {
        of_contents
    } else {
        brightest
    };
    (peak > 0).then_some(peak as f32)
}

pub(super) fn set_stream_light(
    _owner: Owner,
    slot: ProcessorSlot,
    stream: u32,
    kind: u32,
    len: u32,
    data: User<u8>,
) {
    let peak = told_peak(kind, len, data);
    change_stream(slot, stream, |stream| stream.peak = peak);
}

pub(super) fn ignore_three(_owner: u64, _processor: u64, _hint: u64) {}
pub(super) fn ignore_size(_owner: u64, _processor: u64, _is_on: u32, _size: Long) {}
pub(super) fn ignore_four(_owner: u64, _processor: u64, _a: u64, _b: u64) {}
pub(super) fn ignore_five(_owner: u64, _processor: u64, _a: u64, _b: u64, _c: u64) {}
pub(super) fn ignore_six(_owner: u64, _processor: u64, _a: u64, _b: u64, _c: u64, _d: u64) {}

pub(super) fn no_extension(
    _owner: u64,
    _processor: u64,
    id: User<Guid>,
    _len: u32,
    _data: u64,
) -> u32 {
    tracing::debug!(id = ?id.read(), "extension of video processor");
    result::INVALID_ARGUMENT
}

pub(super) fn no_stream_extension(
    _owner: u64,
    _processor: u64,
    _stream: u32,
    id: User<Guid>,
    _len: u32,
    _data: u64,
) -> u32 {
    tracing::debug!(id = ?id.read(), "extension of video stream");
    result::INVALID_ARGUMENT
}

pub(super) fn check_conversion(_owner: Owner, _kinds: u64, request: User<[u32; 5]>) {
    if let Ok([from, from_space, to, to_space, _]) = request.read() {
        let is_known = [from, to]
            .map(Format::from_number)
            .iter()
            .all(Option::is_some)
            && [from_space, to_space]
                .map(Space::from_number)
                .iter()
                .all(Option::is_some);
        let _ = request.write([from, from_space, to, to_space, is_known.into()]);
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn behavior_hints(
    _owner: Owner,
    _processor: u64,
    _width: u32,
    _height: u32,
    _format: u32,
    _count: u32,
    _streams: u64,
    to: User<u32>,
) -> u32 {
    result::of(to.write(0))
}

impl Stream {
    fn field(&self, output_index: u32) -> Option<u32> {
        const UPPER_FIRST: u32 = 1;
        const LOWER_FIRST: u32 = 2;
        match self.fields {
            UPPER_FIRST => Some(output_index & 1),
            LOWER_FIRST => Some(1 - (output_index & 1)),
            _ => None,
        }
    }
}

fn whole([width, height]: [u32; 2]) -> [i32; 4] {
    [0, 0, width as i32, height as i32]
}

fn background(state: &State, space: Space, to: Format) -> [f32; 4] {
    let ([a, b, c, opacity], is_yuv) = state.background;
    if is_yuv && to.is_yuv() {
        return [a, b, c, opacity];
    }
    let from = Space::from_flags(0, is_yuv);
    let conversion = Conversion::new(
        (from, Depth::Eight),
        (space, to.depth),
        &Tuning::default(),
        Light::default(),
    );
    let [a, b, c] = conversion.apply([a, b, c]);
    [a, b, c, opacity]
}

struct Shown {
    view: &'static PictureView,
    stream: Stream,
    index: usize,
    output_index: u32,
}

impl Shown {
    fn layer(&self, state: &State, space: Space, to: &Side, target: [i32; 4]) -> Layer<'static> {
        const FROM_STREAM: u32 = 3;
        let Self {
            view,
            stream,
            index,
            output_index,
        } = self;
        let from = &view.side;
        let size = from.size.map(|side| side as f32);
        let turned = Placement::turned(size, stream.turn);
        let area = stream.target.unwrap_or(target);
        let source = stream
            .source
            .map_or([0.0, 0.0, turned[0], turned[1]], |source| {
                source.map(|edge| edge as f32)
            });
        let from_space = stream.space.space(from.format);
        let mut light = screen_light();
        light.peak = stream.peak.unwrap_or(light.peak);
        let opacity = stream.opacity.unwrap_or(1.0);
        let is_first = *index == 0;
        let has_alpha = from.format.has_alpha && (!is_first || state.alpha_mode == FROM_STREAM);
        let blend = if is_first && state.alpha_mode == FROM_STREAM {
            Blend::ReplaceAll
        } else if opacity < 1.0 || has_alpha || stream.key.is_some() {
            Blend::Over
        } else {
            Blend::Replace
        };
        Layer {
            from,
            conversion: Conversion::new(
                (from_space, from.format.depth),
                (space, to.format.depth),
                &tuning(stream.filters),
                light,
            ),
            placement: Placement {
                size,
                source,
                target: area.map(|edge| edge as f32),
                turn: stream.turn,
                mirrors: stream.mirrors,
            },
            clip: crate::video::intersection(area_of(area), area_of(target)),
            blend,
            opacity,
            has_alpha,
            key: stream.key,
            field: stream.field(*output_index),
            is_top_left: [from_space.is_top_left, space.is_top_left],
        }
    }

    fn is_empty(&self) -> bool {
        let is_nothing = |area: Option<[i32; 4]>| area.is_some_and(|[a, b, c, d]| c <= a || d <= b);
        is_nothing(self.stream.source) || is_nothing(self.stream.target)
    }
}

pub(super) fn blit(
    owner: Owner,
    slot: ProcessorSlot,
    to: Slot<PictureView>,
    _frame: u32,
    count: u32,
    streams: Request<GivenStream>,
) -> u32 {
    let (Some(device), Some(processor), Some(to)) = (owner.get(), slot.get(), to.get()) else {
        return result::INVALID_ARGUMENT;
    };
    let Ok(given) = streams.read_all(count as usize) else {
        return result::INVALID_ARGUMENT;
    };
    device.settle();
    let state = *processor.0.lock();
    let shown: Vec<Shown> = given
        .iter()
        .enumerate()
        .filter(|(_, given)| given.is_enabled != 0)
        .filter_map(|(index, given)| {
            let shown = Shown {
                view: Slot::from_raw(given.input.0).get()?,
                stream: *state.streams.get(index)?,
                index,
                output_index: given.output_index,
            };
            (!shown.is_empty()).then_some(shown)
        })
        .collect();
    post(owner, move |context| {
        const KEEPS: u32 = 2;
        const FROM_BACKGROUND: u32 = 1;
        let side = &*to.side;
        let target = state.target.unwrap_or_else(|| whole(side.size));
        let space = state.space.space(side.format);
        let layers: Vec<_> = shown
            .iter()
            .map(|shown| shown.layer(&state, space, side, target))
            .collect();
        let read = { shown.iter() }.map(|one| Use::reading(one.view.resource, Phase::Pixels));
        let written = Use::writing(to.resource, Phase::Colors);
        let uses: Vec<_> = read.chain([written]).collect();
        let commands = context.use_alone(&uses)?;
        let mut color = background(&state, space, side.format);
        if state.alpha_mode != FROM_BACKGROUND && state.alpha_mode != KEEPS {
            color[3] = 1.0;
        }
        let background = Background {
            color,
            area: area_of(target),
        };
        let device = context.device;
        Processor::of(device)?.record(device, commands, side, Some(background), &layers)?;
        context.dirty = Dirty::ALL;
        Ok(())
    });
    result::OK
}
