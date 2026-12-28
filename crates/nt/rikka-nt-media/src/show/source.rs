use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use rikka_ffmpeg::avcodec::{self, AVCodecParameters};
use rikka_ffmpeg::avutil::{self, AVRational};
use rikka_ffmpeg::{Error, InputContext, Packet, avformat, check};
use rikka_nt_com::{Class as Object, Guid, HResult, Interface, Outcome, status_of, this};
use rikka_nt_kernel::function_table;
use rikka_nt_kernel::subsystem::{User, host_path};
use rikka_nt_shared::Mutex;

use super::filter::{Core, Filter, Work, base, give};
use super::link::{Link, Mark, Room};
use super::memory::{full_path, give_text};
use super::worker::{Order, Worker};
use crate::decoder::SECOND;
use crate::kinds::{Kind, Pictures};
use crate::library::SOURCE_CLASS;
use crate::{avc, keys};

const TICKS: AVRational = AVRational {
    num: 1,
    den: SECOND as i32,
};

struct Film(InputContext);

impl std::fmt::Debug for Film {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Film").finish_non_exhaustive()
    }
}

#[derive(Debug)]
struct Track {
    stream: usize,
    kind: Kind,
    room: Room,
    time_base: AVRational,
    film: Mutex<Film>,
    worker: Worker,
}

#[derive(Debug, Default)]
struct Segment {
    start: i64,
    stop: i64,
    asked_by: Vec<usize>,
}

#[derive(Debug, Default)]
pub(super) struct Reading {
    tracks: Mutex<Vec<Arc<Track>>>,
    path: Mutex<String>,
    duration: AtomicI64,
    segment: Mutex<Segment>,
}

#[derive(Debug)]
struct SourceWork(Arc<Reading>);

#[derive(Debug)]
struct SourceFilter {
    core: Arc<Core>,
    reading: Arc<Reading>,
}

impl Object for SourceFilter {
    const INTERFACES: &'static [&'static Interface] = &[base::<Self>(), &FILE_SOURCE];
}

impl Filter for SourceFilter {
    fn core(&self) -> &Arc<Core> {
        &self.core
    }
}

impl Drop for SourceFilter {
    fn drop(&mut self) {
        self.core.close();
    }
}

const FILE_SOURCE: Interface = Interface {
    id: Guid::new("56a868a6-0ad4-11ce-b03a-0020af0ba770"),
    extends: &[],
    methods: || {
        function_table! {
            Load => load,
            GetCurFile => current_file,
        }
        .to_vec()
    },
};

pub(crate) fn make(id: &Guid, to: User<u64>) -> Outcome {
    let reading = Arc::<Reading>::default();
    let core = Core::new(SOURCE_CLASS, Arc::new(SourceWork(reading.clone())));
    give(SourceFilter { core, reading }, id, to)
}

fn load(filter: u64, name: u64, _kind: u64) -> u32 {
    let done = || {
        let filter = this::<SourceFilter>(filter)?;
        if !filter.reading.tracks.lock().is_empty() {
            return Err(HResult::FAILED);
        }
        let path = full_path(name)?;
        let (tracks, duration) = tracks_of(&host_path(&path)).map_err(|error| {
            tracing::debug!(%error, path, "failed to open a film");
            HResult::NOT_FOUND
        })?;
        if tracks.is_empty() {
            return Err(super::result::NO_ACCEPTABLE_TYPES);
        }
        let reading = &filter.reading;
        reading.duration.store(duration, Ordering::Relaxed);
        reading.segment.lock().stop = duration;
        let names: Vec<_> = tracks.iter().map(Track::name).collect();
        *reading.tracks.lock() = tracks.into_iter().map(Arc::new).collect();
        *reading.path.lock() = path;
        for name in names {
            filter.core.add_output(name)?;
        }
        Ok(HResult::OK)
    };
    status_of(done())
}

fn current_file(filter: u64, to: User<u64>, kind: User<u8>) -> u32 {
    let done = || {
        let path = this::<SourceFilter>(filter)?.reading.path.lock().clone();
        if let Some(kind) = kind.given() {
            Kind {
                major: Guid([0; 16]),
                subtype: Guid([0; 16]),
                is_compressed: false,
                sample_len: 0,
                format: Guid([0; 16]),
                block: Vec::new(),
            }
            .write(kind.address())?;
        }
        give_text(&path, to)
    };
    status_of(done())
}

fn rescaled(value: i64, from: AVRational, to: AVRational) -> i64 {
    unsafe { avutil::av_rescale_q(value, from, to) }
}

fn tracks_of(path: &Path) -> Result<(Vec<Track>, i64), Error> {
    const MICROSECONDS: AVRational = AVRational {
        num: 1,
        den: 1_000_000,
    };
    rikka_ffmpeg::load()?;
    let film = InputContext::open(path)?;
    let duration = unsafe { (*film.as_ptr()).duration };
    let duration = rescaled(duration.max(0), MICROSECONDS, TICKS);
    let mut tracks = Vec::new();
    for kind in [avutil::AVMEDIA_TYPE_VIDEO, avutil::AVMEDIA_TYPE_AUDIO] {
        let Some(index) = film.best_stream(kind, None) else {
            continue;
        };
        let stream = film.stream(index);
        let Some((kind, room)) = described(unsafe { &*stream.codecpar }, stream.avg_frame_rate)
        else {
            tracing::debug!(index, "stream is of a kind nothing here decodes");
            continue;
        };
        let mut own = InputContext::open(path)?;
        own.read_only(index);
        tracks.push(Track {
            stream: index,
            kind,
            room,
            time_base: stream.time_base,
            film: Mutex::new(Film(own)),
            worker: Worker::new()
                .map_err(|status| Error::Unsupported(format!("no event: {status}")))?,
        });
    }
    Ok((tracks, duration))
}

fn described(codec: &AVCodecParameters, rate: AVRational) -> Option<(Kind, Room)> {
    const COUNT: u32 = 8;
    let header = if codec.extradata.is_null() {
        &[][..]
    } else {
        let len = codec.extradata_size.max(0) as usize;
        unsafe { std::slice::from_raw_parts(codec.extradata, len) }
    };
    match codec.codec_id {
        avcodec::AV_CODEC_ID_H264 => {
            const LEAST_LEN: u32 = 1 << 18;
            const BITS: u16 = 24;
            let (units, prefix_len) = avc::units(header)?;
            let size = (codec.width as u32, codec.height as u32);
            let duration = if rate.num > 0 {
                SECOND * i64::from(rate.den) / i64::from(rate.num)
            } else {
                0
            };
            let pictures = Pictures {
                subtype: keys::lettered(b"AVC1"),
                size,
                duration,
                bits: BITS,
                len: 0,
                coded: Some((&units, prefix_len)),
            };
            let kind = Kind::of_pictures(&pictures).pop()?;
            let len = (size.0 * size.1 / 2 * 3).max(LEAST_LEN);
            Some((kind, Room { count: COUNT, len }))
        }
        avcodec::AV_CODEC_ID_AAC => {
            const RAW: u16 = 0xff;
            const LONGEST: u32 = 1 << 15;
            let channels = codec.ch_layout.nb_channels as u32;
            let kind = Kind::of_sound(RAW, channels, codec.sample_rate as u32, 0, header);
            let room = Room {
                count: COUNT,
                len: LONGEST,
            };
            Some((kind, room))
        }
        _ => None,
    }
}

impl Track {
    fn name(&self) -> &'static str {
        if self.kind.major == keys::VIDEO {
            "Video"
        } else {
            "Audio"
        }
    }

    fn run(&self, link: &Link, reading: &Reading) {
        let Ok(mut packet) = Packet::new() else {
            self.worker.finish();
            return;
        };
        'segments: loop {
            let segment = reading.segment();
            self.seek(segment.0);
            let mut is_gap = true;
            let mut is_done = false;
            loop {
                match self.worker.order() {
                    Order::End => break 'segments,
                    Order::Halt => {
                        self.worker.halt();
                        continue 'segments;
                    }
                    Order::Go if is_done => self.worker.wait(),
                    Order::Go => {
                        is_done = match self.read(&mut packet, segment) {
                            Some(mark) => {
                                let mark = Mark {
                                    is_gap: std::mem::take(&mut is_gap),
                                    ..mark
                                };
                                !self.hand_on(link, &packet, mark)
                            }
                            None => {
                                link.end_stream();
                                true
                            }
                        };
                    }
                }
            }
        }
        self.worker.finish();
    }

    fn seek(&self, start: i64) {
        let film = self.film.lock();
        let at = rescaled(start, TICKS, self.time_base);
        let status = unsafe {
            avformat::avformat_seek_file(
                film.0.as_ptr(),
                self.stream as i32,
                i64::MIN,
                at,
                at.max(0),
                0,
            )
        };
        if let Err(error) = check("avformat_seek_file", status) {
            tracing::debug!(%error, start, "failed to seek");
        }
    }

    fn read(&self, packet: &mut Packet, (start, stop): (i64, i64)) -> Option<Mark> {
        let mut film = self.film.lock();
        loop {
            packet.unref();
            match film.0.read_packet(packet) {
                Ok(true) if packet.is_from(self.stream) => break,
                Ok(true) => {}
                Ok(false) => return None,
                Err(error) => {
                    tracing::debug!(%error, "failed to read a film");
                    return None;
                }
            }
        }
        let time = rescaled(packet.stamp().unwrap_or(0), self.time_base, TICKS);
        let duration = rescaled(packet.span(), self.time_base, TICKS);
        if time >= stop {
            return None;
        }
        Some(Mark {
            start: time - start,
            end: time - start + duration.max(1),
            is_sync_point: packet.is_key(),
            is_gap: false,
            is_preroll: time + duration < start,
        })
    }

    fn hand_on(&self, link: &Link, packet: &Packet, mark: Mark) -> bool {
        let done = || -> Outcome<bool> {
            let sample = link.take()?;
            let (memory, room) = sample.memory()?;
            let bytes = packet.bytes();
            if bytes.len() > room {
                tracing::warn!(len = bytes.len(), room, "sample of a film is too long");
                return Ok(true);
            }
            memory.write_all(bytes)?;
            sample.finish(bytes.len(), mark)?;
            Ok(link.send(&sample))
        };
        done().unwrap_or_else(|error| {
            tracing::debug!(?error, "failed to hand a sample on");
            false
        })
    }
}

impl Reading {
    pub(super) fn duration(&self) -> i64 {
        self.duration.load(Ordering::Relaxed)
    }

    pub(super) fn segment(&self) -> (i64, i64) {
        let segment = self.segment.lock();
        (segment.start, segment.stop)
    }

    pub(super) fn seek(&self, core: &Core, output: usize, (start, stop): (i64, i64)) {
        {
            let mut segment = self.segment.lock();
            let is_same = (segment.start, segment.stop) == (start, stop);
            if is_same && !segment.asked_by.is_empty() && !segment.asked_by.contains(&output) {
                segment.asked_by.push(output);
                return;
            }
        }
        let tracks = self.tracks.lock().clone();
        let running: Vec<_> = tracks
            .iter()
            .enumerate()
            .filter(|(_, track)| track.worker.is_running())
            .filter_map(|(index, track)| Some((track, core.link(index)?)))
            .collect();
        for (track, link) in &running {
            track.worker.tell(Order::Halt);
            link.begin_flush();
        }
        for (track, _) in &running {
            track.worker.wait_until_halted();
        }
        *self.segment.lock() = Segment {
            start,
            stop,
            asked_by: vec![output],
        };
        for (track, link) in &running {
            link.end_flush();
            track.worker.tell(Order::Go);
        }
    }
}

impl Work for SourceWork {
    fn accepts(&self, _kind: &Kind) -> bool {
        false
    }

    fn accepted(&self) -> Vec<Kind> {
        Vec::new()
    }

    fn learn(&self, _kind: Option<&Kind>) -> Outcome<()> {
        Ok(())
    }

    fn offered(&self, output: usize) -> Vec<Kind> {
        let tracks = self.0.tracks.lock();
        tracks
            .get(output)
            .map(|track| track.kind.clone())
            .into_iter()
            .collect()
    }

    fn room(&self, output: usize, _kind: &Kind) -> Room {
        const NONE: Room = Room { count: 1, len: 1 };
        let tracks = self.0.tracks.lock();
        tracks.get(output).map_or(NONE, |track| track.room)
    }

    fn begin(&self, core: &Arc<Core>) -> Outcome<()> {
        let tracks = self.0.tracks.lock().clone();
        for (index, track) in tracks.into_iter().enumerate() {
            let Some(link) = core.link(index) else {
                continue;
            };
            link.commit()?;
            let (own, reading) = (track.clone(), self.0.clone());
            track.worker.start(move || own.run(&link, &reading))?;
        }
        Ok(())
    }

    fn end(&self, core: &Core) {
        let tracks = self.0.tracks.lock().clone();
        for (index, track) in tracks.iter().enumerate() {
            track.worker.tell(Order::End);
            if let Some(link) = core.link(index) {
                link.decommit();
            }
        }
        for track in &tracks {
            track.worker.wait_until_ended();
        }
    }

    fn reading(&self) -> Option<Arc<Reading>> {
        Some(self.0.clone())
    }
}
