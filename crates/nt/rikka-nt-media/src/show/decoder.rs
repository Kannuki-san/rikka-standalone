use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rikka_ffmpeg::Frame;
use rikka_nt_com::{Class as Object, Guid, HResult, Interface, Outcome};
use rikka_nt_kernel::subsystem::{Deadline, Event, User, new_event, wait_with_event};
use rikka_nt_shared::Mutex;

use super::filter::{Core, Filter, Work, base, give};
use super::link::{Link, Mark, Room, Sample};
use super::result::{TYPE_NOT_ACCEPTED, WRONG_STATE};
use super::worker::{Order, Worker};
use crate::codec::Class;
use crate::decoder::{Decoder, SECOND};
use crate::kinds::{Kind, Pictures};
use crate::picture::PixelFormat;
use crate::sound::SampleFormat;
use crate::stream::{Choice, Painter, Shape, Stream, sound_bytes};

#[derive(Debug)]
enum Piece {
    Data {
        bytes: Vec<u8>,
        time: Option<i64>,
        duration: i64,
    },
    End,
}

#[derive(Debug, Default)]
struct Queue {
    pieces: VecDeque<Piece>,
    len: usize,
}

#[derive(Debug)]
struct Decoding {
    class: &'static Class,
    stream: Mutex<Option<Stream>>,
    decoder: Mutex<Option<Decoder>>,
    queue: Mutex<Queue>,
    has_room: Event,
    is_refused: AtomicBool,
    worker: Worker,
}

#[derive(Debug)]
struct DecoderFilter(Arc<Core>);

impl Object for DecoderFilter {
    const INTERFACES: &'static [&'static Interface] = &[base::<Self>()];
}

impl Filter for DecoderFilter {
    fn core(&self) -> &Arc<Core> {
        &self.0
    }
}

impl Drop for DecoderFilter {
    fn drop(&mut self) {
        self.0.close();
    }
}

pub(crate) fn make(class: &'static Class, id: &Guid, to: User<u64>) -> Outcome {
    let decoding = Decoding {
        class,
        stream: Mutex::new(None),
        decoder: Mutex::new(None),
        queue: Mutex::default(),
        has_room: new_event(false),
        is_refused: AtomicBool::new(false),
        worker: Worker::new()?,
    };
    let decoding = Arc::new_cyclic(|own| Shared {
        decoding,
        own: own.clone(),
    });
    let core = Core::new(class.id, decoding);
    core.add_input()?;
    core.add_output("Out")?;
    give(DecoderFilter(core), id, to)
}

#[derive(Debug)]
struct Shared {
    decoding: Decoding,
    own: std::sync::Weak<Self>,
}

struct Progress {
    painter: Painter,
    is_gap: bool,
    next_time: i64,
}

impl Queue {
    fn clear(&mut self) {
        *self = Self::default();
    }
}

impl Decoding {
    fn most_len(&self) -> usize {
        if self.class.is_for_sound() {
            1 << 18
        } else {
            1 << 23
        }
    }

    fn wake_giver(&self) {
        if let Err(status) = self.has_room.set() {
            tracing::warn!(%status, "failed to wake a thread");
        }
    }

    fn clear(&self) {
        self.queue.lock().clear();
        self.wake_giver();
    }

    fn put(&self, piece: Piece, len: usize) -> Outcome {
        let mut piece = Some(piece);
        loop {
            {
                let mut queue = self.queue.lock();
                match self.worker.order() {
                    Order::Halt => return Ok(HResult::FALSE),
                    Order::End => return Err(WRONG_STATE),
                    Order::Go => {}
                }
                if queue.len < self.most_len() || queue.pieces.is_empty() {
                    queue.pieces.extend(piece.take());
                    queue.len += len;
                    drop(queue);
                    self.worker.wake();
                    return Ok(HResult::OK);
                }
            }
            wait_with_event(&[], &self.has_room, Deadline::Never)?;
        }
    }

    fn next(&self) -> Option<Piece> {
        let piece = {
            let mut queue = self.queue.lock();
            let piece = queue.pieces.pop_front();
            if let Some(Piece::Data { bytes, .. }) = &piece {
                queue.len -= bytes.len();
            }
            piece
        };
        if piece.is_some() {
            self.wake_giver();
        }
        piece
    }

    fn run(&self, link: &Link) {
        let mut progress = Progress {
            painter: Painter::new(),
            is_gap: true,
            next_time: 0,
        };
        loop {
            match self.worker.order() {
                Order::End => break,
                Order::Halt => {
                    self.worker.halt();
                    progress.is_gap = true;
                    progress.next_time = 0;
                }
                Order::Go => match self.next() {
                    Some(piece) => self.decode(link, piece, &mut progress),
                    None => self.worker.wait(),
                },
            }
        }
        self.worker.finish();
    }

    fn decode(&self, link: &Link, piece: Piece, progress: &mut Progress) {
        let is_end = matches!(piece, Piece::End);
        {
            let mut decoder = self.decoder.lock();
            let Some(decoder) = &mut *decoder else {
                return;
            };
            let done = match piece {
                Piece::Data {
                    bytes,
                    time,
                    duration,
                } => decoder.push(bytes, time, duration),
                Piece::End => decoder.finish(),
            };
            if let Err(error) = done {
                tracing::debug!(%error, "failed to take a sample");
            }
        }
        loop {
            let frame = self.decoder.lock().as_mut().and_then(Decoder::receive);
            let Some(frame) = frame else {
                break;
            };
            if self.worker.order() != Order::Go {
                return;
            }
            if self.is_refused.load(Ordering::Relaxed) {
                continue;
            }
            match self.hand_on(link, &frame, progress) {
                Ok(true) => {}
                Ok(false) => self.is_refused.store(true, Ordering::Relaxed),
                Err(error) => {
                    tracing::debug!(?error, "failed to hand a sample on");
                    self.is_refused.store(true, Ordering::Relaxed);
                }
            }
        }
        if is_end && self.worker.order() == Order::Go {
            link.end_stream();
        }
    }

    fn hand_on(&self, link: &Link, frame: &Frame, progress: &mut Progress) -> Outcome<bool> {
        let start = frame.timestamp().unwrap_or(progress.next_time);
        let sound = Shape::of_sound(frame);
        let duration = match sound {
            Some(Shape::Sound { rate, .. }) => {
                frame.samples() as i64 * SECOND / i64::from(rate.max(1))
            }
            _ if frame.span() > 0 => frame.span(),
            _ => {
                let stream = self.stream.lock();
                stream.as_ref().map_or(0, Stream::picture_duration)
            }
        };
        let end = start + duration;
        progress.next_time = end;
        if end <= 0 {
            return Ok(true);
        }
        let mark = Mark {
            start,
            end,
            is_sync_point: true,
            is_gap: std::mem::take(&mut progress.is_gap),
            is_preroll: false,
        };
        match sound {
            Some(Shape::Sound { rate, .. }) => hand_on_sound(link, frame, rate, mark),
            _ => self.hand_on_picture(link, frame, mark, &mut progress.painter),
        }
    }

    fn hand_on_picture(
        &self,
        link: &Link,
        frame: &Frame,
        mark: Mark,
        painter: &mut Painter,
    ) -> Outcome<bool> {
        let sample = link.take()?;
        let kind = link.kind();
        let room = kind.pictures().ok_or(TYPE_NOT_ACCEPTED)?.room;
        let format = self.format_of(&kind).ok_or(TYPE_NOT_ACCEPTED)?;
        let len = format.len((room.0 as usize, room.1 as usize));
        let (memory, most) = sample.memory()?;
        if len > most {
            return Err(HResult::OUT_OF_MEMORY);
        }
        painter.paint(frame, format, room, memory)?;
        sample.finish(len, mark)?;
        Ok(link.send(&sample))
    }

    fn format_of(&self, kind: &Kind) -> Option<PixelFormat> {
        Choice::all(self.class, None)
            .into_iter()
            .find(|choice| choice.subtype() == kind.subtype)
            .and_then(|choice| match choice {
                Choice::Picture(format) => Some(format),
                Choice::Sound(..) => None,
            })
    }
}

fn hand_on_sound(link: &Link, frame: &Frame, rate: u32, mark: Mark) -> Outcome<bool> {
    const FORMAT: SampleFormat = SampleFormat::Pcm16;
    let wave = link.kind().wave().ok_or(TYPE_NOT_ACCEPTED)?;
    let bytes = sound_bytes(frame, FORMAT, wave.channels).ok_or(HResult::FAILED)?;
    let align = (wave.channels * FORMAT.bytes()) as usize;
    let mut done = 0;
    while done < bytes.len() {
        let sample = link.take()?;
        if rate != wave.rate {
            link.change(&sample, pcm(wave.channels, rate))?;
        }
        let (memory, most) = sample.memory()?;
        let part = &bytes[done..bytes.len().min(done + most / align * align)];
        if part.is_empty() {
            return Err(HResult::OUT_OF_MEMORY);
        }
        memory.write_all(part)?;
        let at =
            |place: usize| mark.start + (place / align) as i64 * SECOND / i64::from(rate.max(1));
        let mark = Mark {
            start: at(done),
            end: at(done + part.len()),
            is_gap: mark.is_gap && done == 0,
            ..mark
        };
        sample.finish(part.len(), mark)?;
        if !link.send(&sample) {
            return Ok(false);
        }
        done += part.len();
    }
    Ok(true)
}

fn pcm(channels: u32, rate: u32) -> Kind {
    const TAG: u16 = 1;
    Kind::of_sound(TAG, channels, rate, 16, &[])
}

impl Work for Shared {
    fn accepts(&self, kind: &Kind) -> bool {
        Stream::of_kind(self.decoding.class, kind).is_ok()
    }

    fn accepted(&self) -> Vec<Kind> {
        let class = self.decoding.class;
        let kind = |subtype: Guid| Kind {
            major: class.major_type(),
            subtype,
            is_compressed: true,
            sample_len: 0,
            format: Guid([0; 16]),
            block: Vec::new(),
        };
        class
            .accepted
            .iter()
            .map(|accepted| kind(accepted.subtype))
            .collect()
    }

    fn learn(&self, kind: Option<&Kind>) -> Outcome<()> {
        let stream = match kind {
            Some(kind) => Some(Stream::of_kind(self.decoding.class, kind)?),
            None => None,
        };
        *self.decoding.stream.lock() = stream;
        Ok(())
    }

    fn offered(&self, _output: usize) -> Vec<Kind> {
        const STEREO: u32 = 2;
        let stream = self.decoding.stream.lock();
        let Some(stream) = &*stream else {
            return Vec::new();
        };
        let shape = stream.shape();
        match shape {
            Some(Shape::Sound { channels, rate }) => vec![pcm(channels.min(STEREO), rate)],
            Some(Shape::Picture { visible, .. }) => {
                let size = (visible.0.next_multiple_of(2), visible.1.next_multiple_of(2));
                let of = |choice: Choice| {
                    let len = choice.len(shape.map(|shape| shape.with_room(size))) as u32;
                    Kind::of_pictures(&Pictures {
                        subtype: choice.subtype(),
                        size,
                        duration: stream.picture_duration(),
                        bits: (u64::from(len) * 8 / u64::from((size.0 * size.1).max(1))) as u16,
                        len,
                        coded: None,
                    })
                };
                let choices = Choice::all(self.decoding.class, shape);
                choices.into_iter().flat_map(of).collect()
            }
            None => Vec::new(),
        }
    }

    fn room(&self, _output: usize, kind: &Kind) -> Room {
        const SOUND: Room = Room {
            count: 8,
            len: 0xc000,
        };
        if self.decoding.class.is_for_sound() {
            return SOUND;
        }
        Room {
            count: 1,
            len: kind.sample_len,
        }
    }

    fn begin(&self, core: &Arc<Core>) -> Outcome<()> {
        let decoding = &self.decoding;
        let (Some(link), Some(own)) = (core.link(0), self.own.upgrade()) else {
            return Ok(());
        };
        let description = {
            let stream = decoding.stream.lock();
            stream.as_ref().map(|stream| stream.description.clone())
        };
        let Some(description) = description else {
            return Ok(());
        };
        let decoder = Decoder::open(&description, false).map_err(|error| {
            tracing::warn!(%error, "failed to open a decoder");
            HResult::FAILED
        })?;
        *decoding.decoder.lock() = Some(decoder);
        decoding.is_refused.store(false, Ordering::Relaxed);
        link.commit()?;
        decoding.worker.start(move || own.decoding.run(&link))?;
        Ok(())
    }

    fn end(&self, core: &Core) {
        let decoding = &self.decoding;
        decoding.worker.tell(Order::End);
        decoding.wake_giver();
        if let Some(link) = core.link(0) {
            link.decommit();
        }
        decoding.worker.wait_until_ended();
        decoding.clear();
        *decoding.decoder.lock() = None;
    }

    fn receive(&self, sample: &Sample) -> Outcome {
        let decoding = &self.decoding;
        if decoding.decoder.lock().is_none() {
            return Ok(HResult::OK);
        }
        if decoding.is_refused.load(Ordering::Relaxed) {
            return Ok(HResult::FALSE);
        }
        let bytes = sample.bytes()?;
        let len = bytes.len();
        let (start, end) = sample.time();
        let duration = start.zip(end).map_or(0, |(start, end)| end - start);
        let piece = Piece::Data {
            bytes,
            time: start,
            duration: if duration > 1 { duration } else { 0 },
        };
        decoding.put(piece, len)
    }

    fn finish(&self) {
        if self.decoding.worker.is_running()
            && let Err(error) = self.decoding.put(Piece::End, 0)
        {
            tracing::debug!(?error, "failed to end a stream");
        }
    }

    fn begin_flush(&self) {
        let decoding = &self.decoding;
        if decoding.worker.is_running() {
            decoding.worker.tell(Order::Halt);
            decoding.clear();
        }
    }

    fn wait_until_halted(&self) {
        self.decoding.worker.wait_until_halted();
    }

    fn end_flush(&self) {
        let decoding = &self.decoding;
        decoding.clear();
        if let Some(decoder) = &mut *decoding.decoder.lock()
            && let Err(error) = decoder.flush()
        {
            tracing::debug!(%error, "failed to empty a decoder");
        }
        decoding.is_refused.store(false, Ordering::Relaxed);
        if decoding.worker.is_running() {
            decoding.worker.tell(Order::Go);
        }
    }
}
