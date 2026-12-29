use std::io;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use rikka_android_binder::{Binder, Caller, Error, Exception, Result};
use rikka_android_fmq::Queue;
use rikka_android_interfaces::android::hardware::audio::common::{SinkMetadata, SourceMetadata};
use rikka_android_interfaces::android::hardware::audio::core::stream_descriptor::AudioBuffer;
use rikka_android_interfaces::android::hardware::audio::core::{
    IStreamCommon, IStreamCommonServer, IStreamIn, IStreamOut, MmapBufferDescriptor,
    StreamDescriptor,
};
use rikka_sync::Mutex;
use rustix::time::{ClockId, clock_gettime};

use crate::command::{BAD_VALUE, COMMAND_LEN, Command, NOT_ENOUGH_DATA, REPLY_LEN, Reply, State};
use crate::sound::{Format, Player, Recorder, Sound};

const OUTPUT_THREAD: &str = "rikka-android-sound-out";
const INPUT_THREAD: &str = "rikka-android-sound-in";
const SAMPLE_LEN: usize = size_of::<f32>();

const RETRY: Duration = Duration::from_secs(1);

struct Silence {
    until: Instant,
    due: Instant,
}

enum Way {
    Out(Option<Box<dyn Player>>),
    In(Option<Box<dyn Recorder>>),
}

struct Worker {
    sound: Arc<dyn Sound>,
    format: Format,
    way: Way,
    commands: Queue,
    replies: Queue,
    data: Queue,
    state: State,
    frames: i64,
    bytes: Vec<u8>,
    samples: Vec<f32>,
    silence: Option<Silence>,
}

fn now() -> i64 {
    let time = clock_gettime(ClockId::Monotonic);
    time.tv_sec * 1_000_000_000 + time.tv_nsec
}

impl Worker {
    fn run(mut self) {
        loop {
            let mut command = [0; COMMAND_LEN];
            self.commands.wait_read(&mut command, None);
            let Some(command) = Command::read(&command) else {
                self.answer(BAD_VALUE, 0);
                continue;
            };
            if command == Command::Exit {
                return;
            }
            let Some(next) = self.state.after(command, matches!(self.way, Way::In(_))) else {
                self.answer(BAD_VALUE, 0);
                continue;
            };
            let result = match command {
                Command::Burst(len) if self.state != State::Paused => self.burst(len),
                _ => Ok(0),
            };
            if next == State::Standby {
                self.rest();
            }
            match result {
                Ok(count) => {
                    self.state = next;
                    self.answer(0, count);
                }
                Err(error) => {
                    tracing::warn!(%error, "stream has lost its device");
                    self.rest();
                    self.answer(NOT_ENOUGH_DATA, 0);
                }
            }
        }
    }

    fn rest(&mut self) {
        match &mut self.way {
            Way::Out(player) => *player = None,
            Way::In(recorder) => *recorder = None,
        }
    }

    fn frame_len(&self) -> usize {
        SAMPLE_LEN * usize::from(self.format.channels)
    }

    fn burst(&mut self, len: i32) -> io::Result<usize> {
        let wished = usize::try_from(len).map_err(io::Error::other)?;
        let room = match self.way {
            Way::Out(_) => self.data.readable(),
            Way::In(_) => self.data.writable(),
        };
        let len = wished.min(room) / self.frame_len() * self.frame_len();
        self.bytes.resize(len, 0);
        self.samples.resize(len / SAMPLE_LEN, 0.0);
        match &mut self.way {
            Way::Out(_) => {
                self.data.read(&mut self.bytes);
                let samples = self.bytes.as_chunks::<SAMPLE_LEN>().0;
                for (sample, bytes) in self.samples.iter_mut().zip(samples) {
                    *sample = f32::from_le_bytes(*bytes);
                }
                self.pass();
            }
            Way::In(_) => {
                self.pass();
                let bytes = self.bytes.as_chunks_mut::<SAMPLE_LEN>().0;
                for (bytes, sample) in bytes.iter_mut().zip(&self.samples) {
                    *bytes = sample.to_le_bytes();
                }
                self.data.write(&self.bytes);
            }
        }
        self.frames += (len / self.frame_len()) as i64;
        Ok(len)
    }

    fn pass(&mut self) {
        let is_silent = self
            .silence
            .as_ref()
            .is_some_and(|silence| Instant::now() < silence.until);
        if !is_silent {
            match self.reach_device() {
                Ok(()) => return self.silence = None,
                Err(error) => {
                    self.rest();
                    let now = Instant::now();
                    let due = match self.silence.take() {
                        Some(silence) => silence.due,
                        None => {
                            tracing::warn!(%error, "sound goes nowhere for now");
                            now
                        }
                    };
                    let until = now + RETRY;
                    self.silence = Some(Silence { until, due });
                }
            }
        }
        self.keep_time();
    }

    fn reach_device(&mut self) -> io::Result<()> {
        match &mut self.way {
            Way::Out(player) => {
                let player = match player {
                    Some(player) => player,
                    None => player.insert(self.sound.player(self.format)?),
                };
                player.play(&self.samples)
            }
            Way::In(recorder) => {
                let recorder = match recorder {
                    Some(recorder) => recorder,
                    None => recorder.insert(self.sound.recorder(self.format)?),
                };
                recorder.record(&mut self.samples)
            }
        }
    }

    fn keep_time(&mut self) {
        let frames = self.samples.len() / usize::from(self.format.channels);
        let lasts = Duration::from_secs_f64(frames as f64 / f64::from(self.format.rate));
        if let Way::In(_) = self.way {
            self.samples.fill(0.0);
        }
        if let Some(silence) = &mut self.silence {
            let now = Instant::now();
            silence.due = silence.due.max(now) + lasts;
            thread::sleep(silence.due - now);
        }
    }

    fn answer(&mut self, status: i32, byte_count: usize) {
        let latency = match &self.way {
            Way::Out(player) => player.as_ref().map(|player| player.latency()),
            Way::In(recorder) => recorder.as_ref().map(|recorder| recorder.latency()),
        };
        let latency = latency.unwrap_or_default();
        let behind = (latency.as_secs_f64() * f64::from(self.format.rate)) as i64;
        let frames = match self.way {
            Way::Out(_) => (self.frames - behind).max(0),
            Way::In(_) => self.frames,
        };
        let reply = Reply {
            status,
            byte_count: byte_count as i32,
            frames,
            time: now(),
            latency,
            state: self.state,
        };
        self.replies.wait_write(&reply.write(), None);
    }
}

#[derive(Debug)]
pub(crate) struct Stream {
    end: Arc<Mutex<Option<Queue>>>,
}

impl Stream {
    pub(crate) fn begin(
        sound: Arc<dyn Sound>,
        format: Format,
        frames: usize,
        is_input: bool,
    ) -> io::Result<(Self, StreamDescriptor)> {
        let frame_len = SAMPLE_LEN * usize::from(format.channels);
        let commands = Queue::new(COMMAND_LEN, 1)?;
        let replies = Queue::new(REPLY_LEN, 1)?;
        let data = Queue::new(1, frame_len * frames)?;
        let descriptor = StreamDescriptor {
            command: Some(commands.descriptor()),
            reply: Some(replies.descriptor()),
            frame_size_bytes: frame_len as i32,
            buffer_size_frames: frames as i64,
            audio: Some(AudioBuffer::Fmq(Some(data.descriptor()))),
        };
        let end = Queue::open(commands.descriptor())?;
        let (name, way) = match is_input {
            true => (INPUT_THREAD, Way::In(None)),
            false => (OUTPUT_THREAD, Way::Out(None)),
        };
        let worker = Worker {
            sound,
            format,
            way,
            commands,
            replies,
            data,
            state: State::Standby,
            frames: 0,
            bytes: Vec::new(),
            samples: Vec::new(),
            silence: None,
        };
        thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || worker.run())?;
        let end = Arc::new(Mutex::new(Some(end)));
        Ok((Self { end }, descriptor))
    }

    fn common(&self) -> Binder {
        let end = Arc::clone(&self.end);
        Binder::new(IStreamCommonServer(Common { end }))
    }
}

fn finish(end: &Mutex<Option<Queue>>) {
    if let Some(mut end) = end.lock().take() {
        end.wait_write(&Command::EXIT, None);
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        finish(&self.end);
    }
}

struct Common {
    end: Arc<Mutex<Option<Queue>>>,
}

fn unsupported() -> Error {
    Error::exception(Exception::UnsupportedOperation, "desktop cannot do this")
}

impl IStreamCommon for Common {
    const INTERFACE_VERSION: i32 = 4;

    fn close(&self, _: Caller) -> Result<()> {
        finish(&self.end);
        Ok(())
    }

    fn create_mmap_buffer(&self, _: Caller) -> Result<Option<MmapBufferDescriptor>> {
        Err(unsupported())
    }
}

impl IStreamOut for Stream {
    const INTERFACE_VERSION: i32 = 4;

    fn get_stream_common(&self, _: Caller) -> Result<Option<Binder>> {
        Ok(Some(self.common()))
    }

    fn update_metadata(&self, _: Caller, _: Option<SourceMetadata>) -> Result<()> {
        Ok(())
    }

    fn get_hw_volume(&self, _: Caller) -> Result<Vec<f32>> {
        Err(unsupported())
    }

    fn set_hw_volume(&self, _: Caller, _: Vec<f32>) -> Result<()> {
        Err(unsupported())
    }
}

impl IStreamIn for Stream {
    const INTERFACE_VERSION: i32 = 4;

    fn get_stream_common(&self, _: Caller) -> Result<Option<Binder>> {
        Ok(Some(self.common()))
    }

    fn update_metadata(&self, _: Caller, _: Option<SinkMetadata>) -> Result<()> {
        Ok(())
    }

    fn get_hw_gain(&self, _: Caller) -> Result<Vec<f32>> {
        Err(unsupported())
    }

    fn set_hw_gain(&self, _: Caller, _: Vec<f32>) -> Result<()> {
        Err(unsupported())
    }
}
