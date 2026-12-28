use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rikka_ffmpeg::Frame;
use rikka_nt_com::{Class as Object, Guid, HResult, Interface, Outcome, hand_out, status_of, this};
use rikka_nt_kernel::function_table;
use rikka_nt_kernel::subsystem::{Long, User, Width};
use rikka_nt_shared::Mutex;

use crate::codec::Class;
use crate::codec_api::CODEC_API;
use crate::decoder::{Decoder, SECOND};
use crate::graphics::{Graphics, Lines};
use crate::keys;
use crate::media::{Attributes, Held, Sample, Value};
use crate::picture::PixelFormat;
use crate::result::{
    INVALID_STREAM, INVALID_TYPE, NEED_MORE_INPUT, NO_MORE_TYPES, NOT_ACCEPTING, STREAM_CHANGE,
    TYPE_NOT_SET,
};
use crate::stream::{Choice, Look, Painter, Shape, Stream, sound_bytes};

const TRANSFORM: Interface = Interface {
    id: Guid::new("bf94c121-5b05-4e6f-8000-ba598961414d"),
    extends: &[],
    methods: || {
        function_table! {
            GetStreamLimits => stream_limits,
            GetStreamCount => stream_count,
            GetStreamIDs => no_stream_numbers,
            GetInputStreamInfo => input_info,
            GetOutputStreamInfo => output_info,
            GetAttributes => attributes,
            GetInputStreamAttributes => no_stream_attributes,
            GetOutputStreamAttributes => output_attributes,
            DeleteInputStream => fixed_streams,
            AddInputStreams => no_more_streams,
            GetInputAvailableType => input_available,
            GetOutputAvailableType => output_available,
            SetInputType => set_input,
            SetOutputType => set_output,
            GetInputCurrentType => input_current,
            GetOutputCurrentType => output_current,
            GetInputStatus => input_status,
            GetOutputStatus => output_status,
            SetOutputBounds => no_bounds,
            ProcessEvent => no_event,
            ProcessMessage => message,
            ProcessInput => process_input,
            ProcessOutput => process_output,
        }
        .to_vec()
    },
};

#[derive(Clone, Debug)]
struct Chosen<T> {
    given: Arc<Attributes>,
    means: T,
}

#[derive(Debug, Default)]
struct State {
    input: Option<Chosen<Stream>>,
    output: Option<Chosen<Choice>>,
    decoder: Option<Decoder>,
    ready: Option<Frame>,
    shape: Option<Shape>,
    look: Look,
    next_time: i64,
    painter: Option<Painter>,
}

#[derive(Debug)]
pub(crate) struct Transform {
    class: &'static Class,
    state: Mutex<State>,
    attributes: Mutex<Option<Arc<Attributes>>>,
    wishes: Mutex<Option<Arc<Attributes>>>,
    graphics: Mutex<Option<Arc<Graphics>>>,
    pub(crate) is_prompt: AtomicBool,
}

impl Object for Transform {
    const INTERFACES: &'static [&'static Interface] = &[&TRANSFORM, &CODEC_API];
}

pub(crate) fn make(class: &'static Class, id: &Guid, to: User<u64>) -> Outcome {
    let transform = Transform {
        class,
        state: Mutex::default(),
        attributes: Mutex::new(None),
        wishes: Mutex::new(None),
        graphics: Mutex::new(None),
        is_prompt: AtomicBool::new(false),
    };
    hand_out(Arc::new(transform), id, to)
}

fn only(stream: u32) -> Outcome<()> {
    if stream == 0 {
        Ok(())
    } else {
        Err(INVALID_STREAM)
    }
}

impl Transform {
    fn attributes(&self) -> Outcome<Arc<Attributes>> {
        if let Some(attributes) = &*self.attributes.lock() {
            return Ok(attributes.clone());
        }
        let made = Arc::new(Attributes::new()?);
        made.set(&keys::LOW_LATENCY, &Value::Number(0))?;
        if !self.class.is_for_sound() {
            made.set(&keys::USES_DIRECT3D, &Value::Number(1))?;
        }
        Ok(self.attributes.lock().get_or_insert(made).clone())
    }

    fn wishes(&self) -> Outcome<Arc<Attributes>> {
        if let Some(wishes) = &*self.wishes.lock() {
            return Ok(wishes.clone());
        }
        let made = Arc::new(Attributes::new()?);
        Ok(self.wishes.lock().get_or_insert(made).clone())
    }

    fn graphics(&self, choice: Option<Choice>) -> Option<Arc<Graphics>> {
        use PixelFormat::{Nv12, P010};
        let fits = matches!(choice, None | Some(Choice::Picture(Nv12 | P010)));
        self.graphics.lock().clone().filter(|_| fits)
    }

    fn wants_low_latency(&self) -> bool {
        let attributes = self.attributes.lock().clone();
        let asked = attributes.and_then(|attributes| attributes.number(&keys::LOW_LATENCY));
        self.is_prompt.load(Ordering::Relaxed) || asked.is_some_and(|asked| asked != 0)
    }

    fn set_input(&self, given: Option<Attributes>, is_test: bool) -> Outcome {
        let chosen = match given {
            Some(given) => Some(Chosen {
                means: Stream::read(self.class, &given)?,
                given: Arc::new(given.copied()?),
            }),
            None => None,
        };
        if is_test {
            return Ok(HResult::OK);
        }
        let shape = chosen.as_ref().and_then(|chosen| chosen.means.shape());
        let fresh = State {
            input: chosen,
            shape,
            ..State::default()
        };
        let before = std::mem::replace(&mut *self.state.lock(), fresh);
        drop(before);
        Ok(HResult::OK)
    }

    fn set_output(&self, given: Option<Attributes>, is_test: bool) -> Outcome {
        let Some(given) = given else {
            let before = self.state.lock().output.take();
            drop(before);
            return Ok(HResult::OK);
        };
        let shape = {
            let state = self.state.lock();
            if state.input.is_none() {
                return Err(TYPE_NOT_SET);
            }
            state.shape
        };
        if given.identifier(&keys::MAJOR_TYPE) != Some(self.class.major_type()) {
            return Err(INVALID_TYPE);
        }
        let means = Choice::all(self.class, shape)
            .into_iter()
            .find(|choice| choice.is(&given, shape))
            .ok_or(INVALID_TYPE)?;
        if is_test {
            return Ok(HResult::OK);
        }
        let chosen = Chosen {
            means,
            given: Arc::new(given.copied()?),
        };
        let before = self.state.lock().output.replace(chosen);
        drop(before);
        Ok(HResult::OK)
    }

    fn take(&self, bytes: Vec<u8>, time: Option<i64>, duration: i64) -> Outcome {
        let is_prompt = self.wants_low_latency();
        let mut state = self.state.lock();
        let decoder = state.decoder(is_prompt)?;
        if let Err(error) = decoder.push(bytes, time, duration) {
            tracing::debug!(%error, "failed to take a sample");
        }
        Ok(HResult::OK)
    }

    fn process_input(&self, sample: &Sample) -> Outcome {
        {
            let mut state = self.state.lock();
            if state.input.is_none() || state.output.is_none() && state.ready.is_none() {
                return Err(TYPE_NOT_SET);
            }
            if !state.is_accepting() {
                return Err(NOT_ACCEPTING);
            }
        }
        let bytes = sample.bytes()?;
        let time = sample.time();
        self.take(bytes, time, sample.duration().unwrap_or(0))
    }

    fn process_output(&self, given: Option<&Sample>, flags: &mut u32) -> Outcome<Option<Sample>> {
        const FORMAT_CHANGED: u32 = 0x100;
        let (chosen, input, frame, shape, time, mut painter) = {
            let mut state = self.state.lock();
            let input = state.input.as_ref().ok_or(TYPE_NOT_SET)?;
            let codec = input.means.description.codec;
            state.advance();
            let Some(frame) = &state.ready else {
                return Err(if state.output.is_some() {
                    NEED_MORE_INPUT
                } else {
                    TYPE_NOT_SET
                });
            };
            let shape = Shape::of(codec, frame);
            let look = Look::of(frame);
            if state.shape != Some(shape) && !state.shape.is_some_and(|known| known.shows(shape)) {
                state.shape = Some(shape);
                state.look = look;
                let before = state.output.take();
                drop(state);
                drop(before);
                *flags = FORMAT_CHANGED;
                return Err(STREAM_CHANGE);
            }
            let Some(chosen) = state.output.clone() else {
                *flags = FORMAT_CHANGED;
                return Err(STREAM_CHANGE);
            };
            if given.is_none() && self.graphics(Some(chosen.means)).is_none() {
                return Err(HResult::INVALID_ARGUMENT);
            }
            let input = state.input.clone().ok_or(TYPE_NOT_SET)?;
            let next = state.next_time;
            let Some(frame) = state.ready.take() else {
                return Err(NEED_MORE_INPUT);
            };
            let time = frame.timestamp().unwrap_or(next);
            let painter = state.painter.take().unwrap_or_else(Painter::new);
            (chosen, input, frame, shape, time, painter)
        };
        let graphics = self
            .graphics(Some(chosen.means))
            .filter(|_| given.is_none());
        let made = match &graphics {
            Some(graphics) => {
                let picture = || {
                    let look = Look::of(&frame);
                    let values = input.means.output(chosen.means, Some(shape), look);
                    Attributes::new_type(&values)
                };
                let wishes = self.wishes.lock().clone();
                match graphics.sample(&chosen.given, picture, wishes.as_deref()) {
                    Ok(sample) => Some(sample),
                    Err(error) => {
                        let mut state = self.state.lock();
                        state.ready = Some(frame);
                        state.painter = Some(painter);
                        return Err(error);
                    }
                }
            }
            None => None,
        };
        let sample = given.or(made.as_ref()).ok_or(HResult::INVALID_ARGUMENT)?;
        let duration = self.duration_of(&frame, shape);
        match (chosen.means, shape) {
            (Choice::Picture(format), Shape::Picture { coded, .. }) => {
                let len = chosen.means.len(Some(shape));
                let paint = |to| painter.paint(&frame, format, coded, to);
                match &graphics {
                    Some(graphics) => {
                        let stride = format.stride(coded.0 as usize);
                        graphics.upload(sample, Lines { stride, len }, paint)?;
                    }
                    None => {
                        sample.fill(len, paint)?;
                    }
                }
                sample.tell_fields(&frame)?;
            }
            (Choice::Sound(format, channels), Shape::Sound { .. }) => {
                let bytes = sound_bytes(&frame, format, channels).ok_or(HResult::FAILED)?;
                sample.fill(bytes.len(), |to| to.write_all(&bytes))?;
            }
            _ => return Err(INVALID_TYPE),
        }
        sample.0.set(&keys::CLEAN_POINT, &Value::Number(1))?;
        sample.place(time, duration)?;
        let mut state = self.state.lock();
        state.next_time = time + duration;
        state.painter = Some(painter);
        drop(state);
        Ok(made)
    }

    fn duration_of(&self, frame: &Frame, shape: Shape) -> i64 {
        match shape {
            Shape::Sound { rate, .. } => frame.samples() as i64 * SECOND / i64::from(rate.max(1)),
            Shape::Picture { .. } if frame.span() > 0 => frame.span(),
            Shape::Picture { .. } => {
                let state = self.state.lock();
                let input = state.input.as_ref();
                input.map_or(0, |input| input.means.picture_duration())
            }
        }
    }

    fn set_manager(&self, manager: u64) -> Outcome {
        if self.class.is_for_sound() {
            return Err(HResult::NOT_IMPLEMENTED);
        }
        let graphics = match manager {
            0 => None,
            manager => Some(Arc::new(Graphics::new(&Held::new(manager)?)?)),
        };
        let before = std::mem::replace(&mut *self.graphics.lock(), graphics);
        drop(before);
        Ok(HResult::OK)
    }

    fn message(&self, message: u32, parameter: u64) -> Outcome {
        const FLUSH: u32 = 0;
        const DRAIN: u32 = 1;
        const SET_DEVICE_MANAGER: u32 = 2;
        match message {
            SET_DEVICE_MANAGER => self.set_manager(parameter),
            FLUSH | DRAIN => self.empty(message == FLUSH),
            _ => Ok(HResult::OK),
        }
    }

    fn empty(&self, forgets: bool) -> Outcome {
        let mut state = self.state.lock();
        if forgets {
            state.ready = None;
        }
        let Some(decoder) = &mut state.decoder else {
            return Ok(HResult::OK);
        };
        let done = if forgets {
            decoder.flush()
        } else {
            decoder.finish()
        };
        if let Err(error) = done {
            tracing::debug!(%error, "failed to empty a decoder");
        }
        Ok(HResult::OK)
    }
}

impl Shape {
    fn shows(self, other: Self) -> bool {
        match (self, other) {
            (
                Self::Picture { coded, visible, .. },
                Self::Picture {
                    coded: other_coded,
                    visible: other_visible,
                    ..
                },
            ) => coded == other_coded && visible == other_visible,
            _ => self == other,
        }
    }
}

impl State {
    fn advance(&mut self) {
        if self.ready.is_none()
            && let Some(decoder) = &mut self.decoder
        {
            self.ready = decoder.receive();
        }
    }

    fn is_accepting(&mut self) -> bool {
        self.advance();
        self.ready.is_none()
    }

    fn decoder(&mut self, is_prompt: bool) -> Outcome<&mut Decoder> {
        let decoder = match self.decoder.take() {
            Some(decoder) => decoder,
            None => {
                let input = self.input.as_ref().ok_or(TYPE_NOT_SET)?;
                Decoder::open(&input.means.description, is_prompt).map_err(|error| {
                    tracing::warn!(%error, "failed to open a decoder");
                    HResult::FAILED
                })?
            }
        };
        Ok(self.decoder.insert(decoder))
    }
}

impl Sample {
    fn tell_fields(&self, frame: &Frame) -> Outcome {
        let is_interlaced = frame.is_interlaced();
        self.0
            .set(&keys::INTERLACED, &Value::Number(is_interlaced.into()))?;
        if is_interlaced {
            let is_bottom_first = !frame.is_top_field_first();
            let value = Value::Number(is_bottom_first.into());
            self.0.set(&keys::BOTTOM_FIELD_FIRST, &value)?;
        }
        Ok(HResult::OK)
    }
}

fn stream_limits(
    _transform: u64,
    least_in: User<u32>,
    most_in: User<u32>,
    least_out: User<u32>,
    most_out: User<u32>,
) -> u32 {
    let done = || {
        for to in [least_in, most_in, least_out, most_out] {
            to.write(1)?;
        }
        Ok(HResult::OK)
    };
    status_of(done())
}

fn stream_count(_transform: u64, inputs: User<u32>, outputs: User<u32>) -> u32 {
    let done = || {
        inputs.write(1)?;
        outputs.write(1)?;
        Ok(HResult::OK)
    };
    status_of(done())
}

fn no_stream_numbers(_transform: u64, _ins: u32, _in: u64, _outs: u32, _out: u64) -> u32 {
    HResult::NOT_IMPLEMENTED.0
}

const WHOLE_SAMPLES: u32 = 0x1 | 0x2;
const FIXED_LEN: u32 = 0x4;
const PROVIDED: u32 = 0x100;

fn input_info(transform: u64, stream: u32, to: User<u32>) -> u32 {
    let done = || {
        only(stream)?;
        this::<Transform>(transform)?;
        to.write_all(&[0, 0, WHOLE_SAMPLES, 0, 0, 0])?;
        Ok(HResult::OK)
    };
    status_of(done())
}

fn output_info(transform: u64, stream: u32, to: User<u32>) -> u32 {
    let done = || {
        only(stream)?;
        let transform = this::<Transform>(transform)?;
        let state = transform.state.lock();
        let chosen = state.output.as_ref().map(|chosen| chosen.means);
        let choices = Choice::all(transform.class, state.shape);
        let len = |choice: &Choice| choice.len(state.shape);
        let len = chosen
            .as_ref()
            .map(len)
            .or_else(|| choices.iter().map(len).max())
            .unwrap_or(0xc000);
        let flags = if transform.class.is_for_sound() {
            WHOLE_SAMPLES
        } else if transform.graphics(chosen).is_some() {
            WHOLE_SAMPLES | FIXED_LEN | PROVIDED
        } else {
            WHOLE_SAMPLES | FIXED_LEN
        };
        to.write_all(&[flags, len as u32, 0])?;
        Ok(HResult::OK)
    };
    status_of(done())
}

fn attributes(transform: u64, to: User<u64>) -> u32 {
    let done = || this::<Transform>(transform)?.attributes()?.0.give(to);
    status_of(done())
}

fn output_attributes(transform: u64, stream: u32, to: User<u64>) -> u32 {
    let done = || {
        only(stream)?;
        this::<Transform>(transform)?.wishes()?.0.give(to)
    };
    status_of(done())
}

fn no_stream_attributes(_transform: u64, _stream: u32, to: User<u64>) -> u32 {
    let _ = Width::of_process().write(to.address(), 0);
    HResult::NOT_IMPLEMENTED.0
}

fn fixed_streams(_transform: u64, _stream: u32) -> u32 {
    HResult::NOT_IMPLEMENTED.0
}

fn no_more_streams(_transform: u64, _count: u32, _numbers: u64) -> u32 {
    HResult::NOT_IMPLEMENTED.0
}

fn input_available(transform: u64, stream: u32, index: u32, to: User<u64>) -> u32 {
    let done = || {
        only(stream)?;
        let transform = this::<Transform>(transform)?;
        let accepted = transform.class.accepted.get(index as usize);
        let accepted = accepted.ok_or(NO_MORE_TYPES)?;
        let made = Attributes::new_type(&[
            (
                keys::MAJOR_TYPE,
                Value::Identifier(transform.class.major_type()),
            ),
            (keys::SUBTYPE, Value::Identifier(accepted.subtype)),
        ])?;
        made.0.give(to)
    };
    status_of(done())
}

fn output_available(transform: u64, stream: u32, index: u32, to: User<u64>) -> u32 {
    let done = || {
        only(stream)?;
        let transform = this::<Transform>(transform)?;
        let values = {
            let state = transform.state.lock();
            let input = state.input.as_ref().ok_or(TYPE_NOT_SET)?;
            let choices = Choice::all(transform.class, state.shape);
            let choice = choices.get(index as usize).ok_or(NO_MORE_TYPES)?;
            input.means.output(*choice, state.shape, state.look)
        };
        Attributes::new_type(&values)?.0.give(to)
    };
    status_of(done())
}

fn given_type(address: u64) -> Outcome<Option<Attributes>> {
    if address == 0 {
        return Ok(None);
    }
    Ok(Some(Attributes(Held::new(address)?)))
}

const TEST_ONLY: u32 = 1;

fn set_input(transform: u64, stream: u32, given: u64, flags: u32) -> u32 {
    let done = || {
        only(stream)?;
        this::<Transform>(transform)?.set_input(given_type(given)?, flags & TEST_ONLY != 0)
    };
    status_of(done())
}

fn set_output(transform: u64, stream: u32, given: u64, flags: u32) -> u32 {
    let done = || {
        only(stream)?;
        this::<Transform>(transform)?.set_output(given_type(given)?, flags & TEST_ONLY != 0)
    };
    status_of(done())
}

fn give_chosen<T>(chosen: Option<Chosen<T>>, to: User<u64>) -> Outcome {
    let chosen = chosen.ok_or(TYPE_NOT_SET)?;
    chosen.given.copied()?.0.give(to)
}

fn input_current(transform: u64, stream: u32, to: User<u64>) -> u32 {
    let done = || {
        only(stream)?;
        let chosen = this::<Transform>(transform)?.state.lock().input.clone();
        give_chosen(chosen, to)
    };
    status_of(done())
}

fn output_current(transform: u64, stream: u32, to: User<u64>) -> u32 {
    let done = || {
        only(stream)?;
        let chosen = this::<Transform>(transform)?.state.lock().output.clone();
        give_chosen(chosen, to)
    };
    status_of(done())
}

fn input_status(transform: u64, stream: u32, to: User<u32>) -> u32 {
    let done = || {
        only(stream)?;
        let transform = this::<Transform>(transform)?;
        let mut state = transform.state.lock();
        if state.input.is_none() || state.output.is_none() {
            return Err(TYPE_NOT_SET);
        }
        to.write(state.is_accepting().into())?;
        Ok(HResult::OK)
    };
    status_of(done())
}

fn output_status(transform: u64, to: User<u32>) -> u32 {
    let done = || {
        let transform = this::<Transform>(transform)?;
        let is_ready = !transform.state.lock().is_accepting();
        to.write(is_ready.into())?;
        Ok(HResult::OK)
    };
    status_of(done())
}

fn no_bounds(_transform: u64, _from: Long, _to: Long) -> u32 {
    HResult::NOT_IMPLEMENTED.0
}

fn no_event(_transform: u64, _stream: u32, _event: u64) -> u32 {
    HResult::NOT_IMPLEMENTED.0
}

fn message(transform: u64, message: u32, parameter: u64) -> u32 {
    let done = || this::<Transform>(transform)?.message(message, parameter);
    status_of(done())
}

fn process_input(transform: u64, stream: u32, sample: u64, flags: u32) -> u32 {
    let done = || {
        only(stream)?;
        if flags != 0 {
            return Err(HResult::INVALID_ARGUMENT);
        }
        this::<Transform>(transform)?.process_input(&Sample::new(sample)?)
    };
    status_of(done())
}

fn process_output(
    transform: u64,
    _flags: u32,
    count: u32,
    buffers: User<u32>,
    status: User<u32>,
) -> u32 {
    let done = || {
        if count != 1 {
            return Err(HResult::INVALID_ARGUMENT);
        }
        let width = Width::of_process();
        only(buffers.read()?)?;
        let sample_at = width.slot(buffers.address(), 1);
        let sample = width.read(sample_at)?;
        let sample = if sample == 0 {
            None
        } else {
            Some(Sample::new(sample)?)
        };
        let mut flags = 0;
        let outcome = this::<Transform>(transform)?.process_output(sample.as_ref(), &mut flags);
        User::<u32>::new(width.slot(buffers.address(), 2)).write(flags)?;
        if let Some(status) = status.given() {
            status.write(0)?;
        }
        if let Some(made) = outcome? {
            made.0.0.give(User::new(sample_at))?;
        }
        Ok(HResult::OK)
    };
    status_of(done())
}
