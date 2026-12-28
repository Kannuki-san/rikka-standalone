use std::io;
use std::sync::Arc;
use std::time::Duration;

use rikka_audio::{
    AudioCapture, AudioEngine, AudioFeed, CaptureConfig, CaptureSource, EngineConfig, Fill,
    PlaybackHandle,
};
use rikka_sync::Mutex;

use crate::sound::{Format, Player, Recorder, Sound};

const NAME: &str = "Android";
const PERIOD: u32 = 480;
/// How many periods wait for the loudspeakers.
const QUEUED_PERIODS: u32 = 2;
/// How long a dead device is waited for at a time.
const PATIENCE: Duration = Duration::from_millis(200);

/// The loudspeakers and microphones of the session.
#[derive(Debug, Default)]
pub struct DesktopSound {
    engine: Mutex<Option<Arc<AudioEngine>>>,
}

impl DesktopSound {
    /// The way to the loudspeakers, made anew when the one before is lost.
    fn engine(&self, rate: u32) -> io::Result<Arc<AudioEngine>> {
        let mut engine = self.engine.lock();
        if let Some(engine) = engine.as_ref().filter(|engine| !engine.is_device_lost()) {
            return Ok(Arc::clone(engine));
        }
        let config = EngineConfig::new().sample_rate(rate).buffer_size(PERIOD);
        let made = Arc::new(AudioEngine::new(config).map_err(io::Error::other)?);
        *engine = Some(Arc::clone(&made));
        Ok(made)
    }
}

impl Sound for DesktopSound {
    fn player(&self, format: Format) -> io::Result<Box<dyn Player>> {
        let engine = self.engine(format.rate)?;
        let (handle, feed) = engine
            .feed(format.rate, format.channels)
            .map_err(io::Error::other)?;
        Ok(Box::new(DesktopPlayer {
            period: Duration::from_secs(PERIOD.into()) / format.rate,
            engine,
            handle,
            feed,
        }))
    }

    fn recorder(&self, format: Format) -> io::Result<Box<dyn Recorder>> {
        let config = CaptureConfig::default()
            .source(CaptureSource::Microphone)
            .sample_rate(format.rate)
            .channels(format.channels)
            .period_frames(PERIOD)
            .node_name(NAME);
        let capture = AudioCapture::start(config).map_err(io::Error::other)?;
        Ok(Box::new(DesktopRecorder { capture, format }))
    }
}

struct DesktopPlayer {
    engine: Arc<AudioEngine>,
    handle: PlaybackHandle,
    feed: AudioFeed,
    period: Duration,
}

impl Player for DesktopPlayer {
    fn play(&mut self, samples: &[f32]) -> io::Result<()> {
        self.feed.write(samples).map_err(io::Error::other)?;
        self.feed
            .wait_until_queued_below(self.period * QUEUED_PERIODS, PATIENCE);
        Ok(())
    }

    fn latency(&self) -> Duration {
        self.feed.queued() + self.engine.output_latency()
    }
}

impl Drop for DesktopPlayer {
    fn drop(&mut self) {
        self.handle.stop();
    }
}

struct DesktopRecorder {
    capture: AudioCapture,
    format: Format,
}

impl Recorder for DesktopRecorder {
    fn record(&mut self, samples: &mut [f32]) -> io::Result<()> {
        match self.capture.fill(samples, PATIENCE) {
            Fill::Filled => {}
            Fill::Silent => samples.fill(0.0),
            Fill::Ended => return Err(io::Error::from(io::ErrorKind::BrokenPipe)),
        }
        Ok(())
    }

    fn latency(&self) -> Duration {
        let frames = self.capture.available() as u32 / u32::from(self.format.channels.max(1));
        Duration::from_secs(frames.into()) / self.format.rate
    }
}
