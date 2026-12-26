use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use libspa::utils::Direction;
use pipewire::core::CoreRc;
use pipewire::keys;
use pipewire::properties::properties;
use pipewire::spa::pod::Pod;
use pipewire::stream::{Stream as Node, StreamFlags, StreamListener, StreamRc, StreamState, Time};
use rikka_nt_abi::NtStatus;
use rikka_nt_kernel::subsystem::{ObjectRef, Protect, allocate, performance_counter, release};

use crate::format::{Format, Sample};

#[derive(Clone, Debug)]
pub(crate) struct Request {
    pub(crate) format: Format,
    pub(crate) flow: Flow,
    pub(crate) capacity: u32,
    pub(crate) period: u32,
    pub(crate) waits_for: u32,
    pub(crate) target: Option<String>,
    pub(crate) title: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Flow {
    Render,
    Capture,
    Loopback,
}

#[derive(Debug)]
pub(crate) struct Shared {
    pub(crate) format: Format,
    pub(crate) flow: Flow,
    pub(crate) capacity: u32,
    pub(crate) period: u32,
    waits_for: u32,
    ring: usize,
    written: AtomicU64,
    taken: AtomicU64,
    fed: AtomicU64,
    last_fed: AtomicU64,
    stamp: AtomicU64,
    delay: AtomicU64,
    is_running: AtomicBool,
    is_lost: AtomicBool,
    pub(crate) event: OnceLock<ObjectRef>,
    peak: AtomicU32,
}

impl Drop for Shared {
    fn drop(&mut self) {
        if let Err(status) = release(self.ring) {
            tracing::warn!(%status, "failed to release sound buffer");
        }
    }
}

impl Shared {
    pub(crate) fn new(request: &Request) -> Result<Self, NtStatus> {
        let len = 2 * request.capacity as usize * request.format.frame_len();
        Ok(Self {
            format: request.format,
            flow: request.flow,
            capacity: request.capacity,
            period: request.period,
            waits_for: request.waits_for,
            ring: allocate(len, Protect::READ_WRITE)?.start,
            written: AtomicU64::new(0),
            taken: AtomicU64::new(0),
            fed: AtomicU64::new(0),
            last_fed: AtomicU64::new(0),
            stamp: AtomicU64::new(0),
            delay: AtomicU64::new(0),
            is_running: AtomicBool::new(false),
            is_lost: AtomicBool::new(false),
            event: OnceLock::new(),
            peak: AtomicU32::new(0),
        })
    }

    pub(crate) fn is_running(&self) -> bool {
        self.is_running.load(Ordering::Acquire)
    }

    pub(crate) fn set_running(&self, is_running: bool) {
        self.is_running.store(is_running, Ordering::Release);
    }

    pub(crate) fn is_lost(&self) -> bool {
        self.is_lost.load(Ordering::Acquire)
    }

    pub(crate) fn filled(&self) -> u32 {
        let taken = self.taken.load(Ordering::Acquire);
        (self.written.load(Ordering::Acquire) - taken) as u32
    }

    pub(crate) fn written(&self) -> u64 {
        self.written.load(Ordering::Acquire)
    }

    pub(crate) fn taken(&self) -> u64 {
        self.taken.load(Ordering::Acquire)
    }

    pub(crate) fn stamp(&self) -> u64 {
        self.stamp.load(Ordering::Acquire)
    }

    pub(crate) fn peak(&self) -> f32 {
        if self.is_running() {
            f32::from_bits(self.peak.load(Ordering::Relaxed))
        } else {
            0.0
        }
    }

    fn place(&self, frame: u64) -> usize {
        let index = (frame % u64::from(self.capacity)) as usize;
        self.ring + index * self.format.frame_len()
    }

    pub(crate) fn room(&self) -> u64 {
        self.place(self.written()) as u64
    }

    pub(crate) fn waiting(&self, count: u32) -> u64 {
        let first = self.place(self.taken());
        self.bridge(first, count, |overflow, start, len| unsafe {
            std::ptr::copy_nonoverlapping(start as *const u8, overflow as *mut u8, len);
        });
        first as u64
    }

    fn bridge(&self, first: usize, count: u32, copy: impl FnOnce(usize, usize, usize)) {
        let frame_len = self.format.frame_len();
        let end = self.ring + self.capacity as usize * frame_len;
        let overflow = (first + count as usize * frame_len).saturating_sub(end);
        if overflow > 0 {
            copy(end, self.ring, overflow);
        }
    }

    pub(crate) fn commit(&self, count: u32) {
        let first = self.place(self.written());
        self.bridge(first, count, |overflow, start, len| unsafe {
            std::ptr::copy_nonoverlapping(overflow as *const u8, start as *mut u8, len);
        });
        self.written.fetch_add(count.into(), Ordering::AcqRel);
    }

    pub(crate) fn consume(&self, count: u32) {
        self.taken.fetch_add(count.into(), Ordering::AcqRel);
    }

    pub(crate) fn reset(&self) {
        self.written.store(0, Ordering::Release);
        self.taken.store(0, Ordering::Release);
        self.fed.store(0, Ordering::Release);
        self.last_fed.store(0, Ordering::Release);
        self.stamp.store(0, Ordering::Release);
        self.delay.store(0, Ordering::Release);
    }

    pub(crate) fn position(&self, now: u64) -> u64 {
        const TICKS_PER_SECOND: u64 = 10_000_000;
        if self.flow != Flow::Render {
            return self.written();
        }
        let stamp = self.stamp();
        let mut heard = self.fed.load(Ordering::Acquire);
        heard = heard.saturating_sub(self.delay());
        if self.is_running() {
            let since = now.saturating_sub(stamp);
            heard += since * u64::from(self.format.rate) / TICKS_PER_SECOND;
        }
        let coming = self.last_fed.load(Ordering::Acquire).saturating_sub(heard);
        self.taken().saturating_sub(coming)
    }

    pub(crate) fn delay(&self) -> u64 {
        self.delay.load(Ordering::Acquire)
    }

    fn process(&self, area: &mut [u8]) -> usize {
        let frame_len = self.format.frame_len();
        let count = (area.len() / frame_len) as u32;
        let moved = if self.is_running() {
            match self.flow {
                Flow::Render => self.play(area, count),
                Flow::Capture | Flow::Loopback => self.record(area, count),
            }
        } else {
            0
        };
        if self.flow == Flow::Render {
            let rest = moved * frame_len..count as usize * frame_len;
            area[rest].fill(self.format.sample.silence());
            if self.is_running() {
                let before = self.fed.fetch_add(count.into(), Ordering::AcqRel);
                if moved > 0 {
                    self.last_fed
                        .store(before + moved as u64, Ordering::Release);
                }
            }
        }
        count as usize
    }

    fn play(&self, area: &mut [u8], count: u32) -> usize {
        let count = count.min(self.filled());
        let len = count as usize * self.format.frame_len();
        let first = self.place(self.taken());
        self.copy_ring(first, len, |ring, at, len| unsafe {
            std::ptr::copy_nonoverlapping(ring as *const u8, area[at..].as_mut_ptr(), len);
        });
        self.note_peak(&area[..len]);
        self.consume(count);
        count as usize
    }

    fn record(&self, area: &[u8], count: u32) -> usize {
        let count = count.min(self.capacity);
        let overflow = (self.filled() + count).saturating_sub(self.capacity);
        if overflow > 0 {
            return 0;
        }
        let len = count as usize * self.format.frame_len();
        let first = self.place(self.written());
        self.copy_ring(first, len, |ring, at, len| unsafe {
            std::ptr::copy_nonoverlapping(area[at..].as_ptr(), ring as *mut u8, len);
        });
        self.note_peak(&area[..len]);
        self.written.fetch_add(count.into(), Ordering::AcqRel);
        count as usize
    }

    fn copy_ring(&self, first: usize, len: usize, mut copy: impl FnMut(usize, usize, usize)) {
        let end = self.ring + self.capacity as usize * self.format.frame_len();
        let before = len.min(end - first);
        copy(first, 0, before);
        if len > before {
            copy(self.ring, before, len - before);
        }
    }

    fn note_peak(&self, bytes: &[u8]) {
        if self.format.sample != Sample::Float {
            return;
        }
        let samples = bytes
            .as_chunks()
            .0
            .iter()
            .map(|bytes| f32::from_le_bytes(*bytes));
        let peak = samples.fold(0.0_f32, |peak, sample| peak.max(sample.abs()));
        self.peak.store(peak.to_bits(), Ordering::Relaxed);
    }

    fn note_time(&self, time: &Time) {
        let rate = time.rate();
        let delay = u64::try_from(time.delay()).unwrap_or(0);
        let device = match rate.denom {
            0 => 0,
            denom => delay * u64::from(rate.num) * u64::from(self.format.rate) / u64::from(denom),
        };
        self.delay
            .store(device + time.buffered(), Ordering::Release);
        self.stamp
            .store(performance_counter() as u64, Ordering::Release);
    }
}

pub(crate) struct Link {
    stream: StreamRc,
    _listener: StreamListener<()>,
}

impl Link {
    pub(crate) fn connect(
        core: &CoreRc,
        request: &Request,
        shared: Arc<Shared>,
    ) -> Result<Self, pipewire::Error> {
        let Request {
            format,
            flow,
            period,
            target,
            title,
            ..
        } = request;
        let (direction, category) = match flow {
            Flow::Render => (Direction::Output, "Playback"),
            Flow::Capture | Flow::Loopback => (Direction::Input, "Capture"),
        };
        let mut properties = properties! {
            *keys::MEDIA_TYPE => "Audio",
            *keys::MEDIA_CATEGORY => category,
            *keys::APP_NAME => title.as_str(),
            *keys::NODE_NAME => title.as_str(),
            *keys::NODE_LATENCY => format!("{period}/{}", format.rate),
        };
        if *flow == Flow::Loopback {
            properties.insert(*keys::STREAM_CAPTURE_SINK, "true");
        }
        if let Some(target) = target {
            properties.insert(*keys::TARGET_OBJECT, target.as_str());
        }
        let stream = StreamRc::new(core.clone(), title, properties)?;
        let failed = shared.clone();
        let listener = stream
            .add_local_listener_with_user_data(())
            .state_changed(move |_, (), _, state| {
                if let StreamState::Error(reason) = state {
                    tracing::warn!("sound stream failed: {reason}");
                    failed.is_lost.store(true, Ordering::Release);
                }
            })
            .process(move |node, ()| process(node, &shared))
            .register()?;
        let pod = format.to_pod();
        let pod = Pod::from_bytes(&pod).ok_or(pipewire::Error::CreationFailed)?;
        stream.connect(
            direction,
            None,
            StreamFlags::AUTOCONNECT
                | StreamFlags::MAP_BUFFERS
                | StreamFlags::RT_PROCESS
                | StreamFlags::INACTIVE,
            &mut [pod],
        )?;
        Ok(Self {
            stream,
            _listener: listener,
        })
    }

    pub(crate) fn set_active(&self, is_active: bool) -> Result<(), pipewire::Error> {
        self.stream.set_active(is_active)
    }

    pub(crate) fn set_volumes(&self, volumes: &[f32]) -> Result<(), pipewire::Error> {
        self.stream
            .set_control(libspa::sys::SPA_PROP_channelVolumes, volumes)
    }
}

fn process(node: &Node, shared: &Shared) {
    let Some(mut buffer) = node.dequeue_buffer() else {
        return;
    };
    let requested = usize::try_from(buffer.requested()).unwrap_or(usize::MAX);
    let Some(data) = buffer.datas_mut().first_mut() else {
        return;
    };
    let frame_len = shared.format.frame_len();
    if shared.flow == Flow::Render {
        let filled = data.data().map_or(0, |bytes| {
            let room = bytes.len() / frame_len;
            let count = if requested == 0 {
                room
            } else {
                requested.min(room)
            };
            shared.process(&mut bytes[..count * frame_len])
        });
        let chunk = data.chunk_mut();
        *chunk.offset_mut() = 0;
        *chunk.stride_mut() = i32::try_from(frame_len).unwrap_or(i32::MAX);
        *chunk.size_mut() = u32::try_from(filled * frame_len).unwrap_or(u32::MAX);
    } else {
        let (offset, len) = (data.chunk().offset() as usize, data.chunk().size() as usize);
        if let Some(bytes) = data
            .data()
            .and_then(|bytes| bytes.get_mut(offset..offset + len))
        {
            shared.process(bytes);
        }
    }
    drop(buffer);
    if let Ok(time) = node.time() {
        shared.note_time(&time);
    }
    if shared.is_running()
        && shared.capacity - shared.filled() >= shared.waits_for
        && let Some(event) = shared.event.get()
    {
        let _ = event.set_event();
    }
}
